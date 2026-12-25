//! What a plugin may be given beyond the extension host's own API: storage, brokered HTTP,
//! sign-ins, manifest metadata, and the entity links between threads and the things they work on.

pub mod auth;
pub mod fetch;
pub mod links;
pub mod manifest;
pub mod store;

pub use auth::AuthStatus;
pub use auth::PendingBrowser;
pub use auth::PendingDevice;
pub use auth::PluginAuth;
pub use fetch::Credentials;
pub use fetch::FetchReply;
pub use fetch::FetchRequest;
pub use fetch::Fetcher;
pub use fetch::HostPolicy;
pub use links::EntityLink;
pub use links::LinkChange;
pub use links::LinkIndex;
pub use manifest::scopes_of;
pub use manifest::Contributes;
pub use manifest::MethodDescriptor;
pub use manifest::PluginManifest;
pub use manifest::ProviderDescriptor;
pub use manifest::SettingDefinition;
pub use store::PluginStore;
pub use store::PluginStores;
