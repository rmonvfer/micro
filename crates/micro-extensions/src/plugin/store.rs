//! Storage a plugin keeps of its own: a key-value table and a SQLite database in one file.

use rusqlite::hooks::AuthAction;
use rusqlite::hooks::AuthContext;
use rusqlite::hooks::Authorization;
use rusqlite::params_from_iter;
use rusqlite::types::Value as SqlValue;
use rusqlite::types::ValueRef;
use rusqlite::Connection;
use serde_json::json;
use serde_json::Map;
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;

/// Most rows one query hands back.
const MAX_ROWS: usize = 10_000;
/// Most entries one key listing hands back.
const MAX_LISTED: usize = 1_000;

/// What the result of a statement that changes rows says.
#[derive(Debug, Clone, PartialEq)]
pub struct Changes {
    pub changes: usize,
    pub last_insert_rowid: i64,
}

/// One plugin's storage.
pub struct PluginStore {
    connection: Mutex<Connection>,
}

impl PluginStore {
    /// The storage in `path`, created with its parent directories when it is not there.
    pub fn open(path: &Path) -> Result<PluginStore, String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
        }
        let connection = Connection::open(path)
            .map_err(|error| format!("cannot open {}: {error}", path.display()))?;
        PluginStore::prepare(connection)
    }

    pub fn open_in_memory() -> Result<PluginStore, String> {
        PluginStore::prepare(Connection::open_in_memory().map_err(|error| error.to_string())?)
    }

    fn prepare(connection: Connection) -> Result<PluginStore, String> {
        connection
            .execute_batch(
                "PRAGMA journal_mode = WAL;
                 PRAGMA synchronous = NORMAL;
                 CREATE TABLE IF NOT EXISTS __kv (
                     scope TEXT NOT NULL,
                     key TEXT NOT NULL,
                     value TEXT NOT NULL,
                     PRIMARY KEY (scope, key)
                 ) WITHOUT ROWID;",
            )
            .map_err(|error| error.to_string())?;
        Ok(PluginStore {
            connection: Mutex::new(connection),
        })
    }

    fn connection(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.connection
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn kv_get(&self, scope: &str, key: &str) -> Result<Option<Value>, String> {
        let connection = self.connection();
        let mut statement = connection
            .prepare_cached("SELECT value FROM __kv WHERE scope = ?1 AND key = ?2")
            .map_err(|error| error.to_string())?;
        let mut rows = statement
            .query([scope, key])
            .map_err(|error| error.to_string())?;
        match rows.next().map_err(|error| error.to_string())? {
            Some(row) => {
                let text: String = row.get(0).map_err(|error| error.to_string())?;
                Ok(serde_json::from_str(&text).ok())
            }
            None => Ok(None),
        }
    }

    pub fn kv_set(&self, scope: &str, key: &str, value: &Value) -> Result<(), String> {
        let text = serde_json::to_string(value).map_err(|error| error.to_string())?;
        self.connection()
            .execute(
                "INSERT INTO __kv (scope, key, value) VALUES (?1, ?2, ?3)
                 ON CONFLICT(scope, key) DO UPDATE SET value = excluded.value",
                [scope, key, text.as_str()],
            )
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    pub fn kv_delete(&self, scope: &str, key: &str) -> Result<bool, String> {
        let removed = self
            .connection()
            .execute(
                "DELETE FROM __kv WHERE scope = ?1 AND key = ?2",
                [scope, key],
            )
            .map_err(|error| error.to_string())?;
        Ok(removed > 0)
    }

    /// Every entry in a scope whose key starts with `prefix`, in key order.
    pub fn kv_list(&self, scope: &str, prefix: &str) -> Result<Vec<(String, Value)>, String> {
        let connection = self.connection();
        let mut statement = connection
            .prepare_cached(
                "SELECT key, value FROM __kv
                 WHERE scope = ?1 AND substr(key, 1, length(?2)) = ?2
                 ORDER BY key LIMIT ?3",
            )
            .map_err(|error| error.to_string())?;
        let rows = statement
            .query_map(rusqlite::params![scope, prefix, MAX_LISTED as i64], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|error| error.to_string())?;
        let mut listed = Vec::new();
        for row in rows {
            let (key, text) = row.map_err(|error| error.to_string())?;
            if let Ok(value) = serde_json::from_str(&text) {
                listed.push((key, value));
            }
        }
        Ok(listed)
    }

    /// Run a statement that changes data or schema.
    pub fn sql_exec(&self, sql: &str, params: &[Value]) -> Result<Changes, String> {
        let connection = self.connection();
        let _guard = Restricted::on(&connection);
        let changes = connection
            .execute(sql, params_from_iter(params.iter().map(to_sql)))
            .map_err(|error| error.to_string())?;
        Ok(Changes {
            changes,
            last_insert_rowid: connection.last_insert_rowid(),
        })
    }

    /// Run a query and return each row as an object keyed by column name.
    pub fn sql_query(&self, sql: &str, params: &[Value]) -> Result<Vec<Value>, String> {
        let connection = self.connection();
        let _guard = Restricted::on(&connection);
        let mut statement = connection.prepare(sql).map_err(|error| error.to_string())?;
        let columns: Vec<String> = statement
            .column_names()
            .into_iter()
            .map(str::to_string)
            .collect();
        let mut rows = statement
            .query(params_from_iter(params.iter().map(to_sql)))
            .map_err(|error| error.to_string())?;
        let mut found = Vec::new();
        while let Some(row) = rows.next().map_err(|error| error.to_string())? {
            if found.len() >= MAX_ROWS {
                return Err(format!("the query returned more than {MAX_ROWS} rows"));
            }
            let mut object = Map::new();
            for (index, name) in columns.iter().enumerate() {
                let value = row.get_ref(index).map_err(|error| error.to_string())?;
                object.insert(name.clone(), from_sql(value));
            }
            found.push(Value::Object(object));
        }
        Ok(found)
    }
}

/// Holds the authorizer that keeps a plugin's own SQL to its own tables, and lifts it again.
struct Restricted<'a>(&'a Connection);

impl<'a> Restricted<'a> {
    fn on(connection: &'a Connection) -> Restricted<'a> {
        connection.authorizer(Some(authorize));
        Restricted(connection)
    }
}

impl Drop for Restricted<'_> {
    fn drop(&mut self) {
        self.0
            .authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
    }
}

/// Tables micro keeps for itself. SQLite's own schema table is not among them: creating a table
/// writes to it, and SQLite refuses a plugin's direct writes there anyway.
fn reserved(table: &str) -> bool {
    table.starts_with("__")
}

fn authorize(context: AuthContext<'_>) -> Authorization {
    match context.action {
        AuthAction::Attach { .. } | AuthAction::Detach { .. } => Authorization::Deny,
        AuthAction::Pragma { pragma_name, .. } => match pragma_name {
            "table_info" | "table_xinfo" | "foreign_keys" | "user_version" | "index_list"
            | "index_info" | "foreign_key_list" => Authorization::Allow,
            _ => Authorization::Deny,
        },
        AuthAction::Read { table_name, .. }
        | AuthAction::Insert { table_name }
        | AuthAction::Update { table_name, .. }
        | AuthAction::Delete { table_name }
        | AuthAction::CreateTable { table_name }
        | AuthAction::DropTable { table_name }
        | AuthAction::CreateIndex { table_name, .. }
        | AuthAction::DropIndex { table_name, .. }
        | AuthAction::AlterTable { table_name, .. }
            if reserved(table_name) =>
        {
            Authorization::Deny
        }
        AuthAction::Function {
            function_name: "load_extension",
        } => Authorization::Deny,
        _ => Authorization::Allow,
    }
}

fn to_sql(value: &Value) -> SqlValue {
    match value {
        Value::Null => SqlValue::Null,
        Value::Bool(flag) => SqlValue::Integer(*flag as i64),
        Value::Number(number) => match number.as_i64() {
            Some(integer) => SqlValue::Integer(integer),
            None => SqlValue::Real(number.as_f64().unwrap_or_default()),
        },
        Value::String(text) => SqlValue::Text(text.clone()),
        other => SqlValue::Text(other.to_string()),
    }
}

fn from_sql(value: ValueRef<'_>) -> Value {
    match value {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(integer) => json!(integer),
        ValueRef::Real(real) => json!(real),
        ValueRef::Text(text) => Value::String(String::from_utf8_lossy(text).into_owned()),
        ValueRef::Blob(blob) => {
            use base64::Engine as _;
            Value::String(base64::engine::general_purpose::STANDARD.encode(blob))
        }
    }
}

/// Every plugin's storage, opened on first use.
pub struct PluginStores {
    root: PathBuf,
    open: Mutex<HashMap<String, Arc<PluginStore>>>,
}

impl PluginStores {
    /// Storage kept under `root/<plugin>/store.db`.
    pub fn new(root: impl Into<PathBuf>) -> PluginStores {
        PluginStores {
            root: root.into(),
            open: Mutex::new(HashMap::new()),
        }
    }

    /// Storage under micro's data directory.
    pub fn in_data_dir() -> Option<PluginStores> {
        Some(PluginStores::new(micro_dirs::data_dir()?.join("plugins")))
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn get(&self, plugin: &str) -> Result<Arc<PluginStore>, String> {
        let mut open = self
            .open
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(store) = open.get(plugin) {
            return Ok(Arc::clone(store));
        }
        let store = Arc::new(PluginStore::open(
            &self.root.join(directory_name(plugin)).join("store.db"),
        )?);
        open.insert(plugin.to_string(), Arc::clone(&store));
        Ok(store)
    }
}

/// A plugin name made safe to be one directory: scopes and slashes become dashes.
pub fn directory_name(plugin: &str) -> String {
    let cleaned: String = plugin
        .trim_start_matches('@')
        .chars()
        .map(|letter| match letter {
            'a'..='z' | 'A'..='Z' | '0'..='9' | '-' | '_' | '.' => letter,
            _ => '-',
        })
        .collect();
    let cleaned = cleaned.trim_matches('.').to_string();
    match cleaned.is_empty() {
        true => "plugin".to_string(),
        false => cleaned,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_come_back_as_they_were_stored_and_scopes_stay_apart() {
        let store = PluginStore::open_in_memory().unwrap();
        store
            .kv_set("global", "filter", &json!({ "state": "open" }))
            .unwrap();
        store
            .kv_set("project:/a", "filter", &json!("mine"))
            .unwrap();
        assert_eq!(
            store.kv_get("global", "filter").unwrap(),
            Some(json!({ "state": "open" }))
        );
        assert_eq!(
            store.kv_get("project:/a", "filter").unwrap(),
            Some(json!("mine"))
        );
        assert_eq!(store.kv_get("project:/b", "filter").unwrap(), None);

        store.kv_set("global", "filter", &json!(1)).unwrap();
        assert_eq!(store.kv_get("global", "filter").unwrap(), Some(json!(1)));
        assert!(store.kv_delete("global", "filter").unwrap());
        assert!(!store.kv_delete("global", "filter").unwrap());
    }

    #[test]
    fn listing_filters_by_prefix_in_key_order() {
        let store = PluginStore::open_in_memory().unwrap();
        for key in ["b/2", "a/1", "b/1", "c"] {
            store.kv_set("global", key, &json!(key)).unwrap();
        }
        let listed: Vec<String> = store
            .kv_list("global", "b/")
            .unwrap()
            .into_iter()
            .map(|(key, _)| key)
            .collect();
        assert_eq!(listed, ["b/1", "b/2"]);
        assert_eq!(store.kv_list("global", "").unwrap().len(), 4);
    }

    #[test]
    fn sql_round_trips_rows_and_parameters() {
        let store = PluginStore::open_in_memory().unwrap();
        store
            .sql_exec(
                "CREATE TABLE issues (id INTEGER PRIMARY KEY, title TEXT, score REAL, open INTEGER)",
                &[],
            )
            .unwrap();
        let inserted = store
            .sql_exec(
                "INSERT INTO issues (title, score, open) VALUES (?1, ?2, ?3)",
                &[json!("Fix it"), json!(1.5), json!(true)],
            )
            .unwrap();
        assert_eq!(inserted.changes, 1);
        assert_eq!(inserted.last_insert_rowid, 1);

        let rows = store
            .sql_query(
                "SELECT id, title, score, open FROM issues WHERE title = ?1",
                &[json!("Fix it")],
            )
            .unwrap();
        assert_eq!(
            rows,
            [json!({ "id": 1, "title": "Fix it", "score": 1.5, "open": 1 })]
        );
    }

    #[test]
    fn plugin_sql_cannot_reach_the_key_value_table_or_other_files() {
        let store = PluginStore::open_in_memory().unwrap();
        store.kv_set("global", "secret", &json!("x")).unwrap();
        assert!(store.sql_query("SELECT * FROM __kv", &[]).is_err());
        assert!(store.sql_exec("DROP TABLE __kv", &[]).is_err());
        assert!(store
            .sql_exec("ATTACH DATABASE '/tmp/elsewhere.db' AS other", &[])
            .is_err());
        assert!(store
            .sql_query("PRAGMA journal_mode = DELETE", &[])
            .is_err());
        // The restriction lifts once the statement is done, so micro's own access still works.
        assert_eq!(store.kv_get("global", "secret").unwrap(), Some(json!("x")));
        assert!(store.sql_query("SELECT 1 AS one", &[]).is_ok());
    }

    #[test]
    fn a_database_persists_in_its_file_and_names_are_made_safe() {
        let directory = tempfile::tempdir().unwrap();
        let stores = PluginStores::new(directory.path());
        stores
            .get("@micro/github-issues")
            .unwrap()
            .kv_set("global", "k", &json!(7))
            .unwrap();

        let reopened = PluginStores::new(directory.path());
        assert_eq!(
            reopened
                .get("@micro/github-issues")
                .unwrap()
                .kv_get("global", "k")
                .unwrap(),
            Some(json!(7))
        );
        assert!(directory
            .path()
            .join("micro-github-issues/store.db")
            .exists());
        assert_eq!(directory_name("../../etc"), "-..-etc");
        assert_eq!(directory_name("///"), "---");
        assert_eq!(directory_name(""), "plugin");
    }
}
