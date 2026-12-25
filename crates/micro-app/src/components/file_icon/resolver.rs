//! File rules from @pierre/trees 1.0.0 and the overrides in T3 Code's pierre-icons.ts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Resolution {
    pub name: &'static str,
    pub token: Option<&'static str>,
}

impl Resolution {
    fn remapped(name: &'static str) -> Self {
        Self { name, token: None }
    }
}

macro_rules! builtin {
    ($token:literal) => {
        Resolution {
            name: concat!("file-tree-builtin-", $token),
            token: Some($token),
        }
    };
}

pub(super) fn resolve(path: &str, mime: Option<&str>) -> Resolution {
    let mut found = resolve_path(path);
    if found.name == "file-tree-builtin-image" {
        found.token = Some("image");
    }
    if found.token == Some("default")
        && let Some(path) = mime.and_then(mime_path)
    {
        return resolve_path(path);
    }
    found
}

pub(super) fn resolve_path(path: &str) -> Resolution {
    let name = path.rsplit('/').next().unwrap_or(path).to_lowercase();
    let extensions = || name.match_indices('.').map(|(index, _)| &name[index + 1..]);
    named_override(&name)
        .or_else(|| extensions().find_map(extension_override))
        .or_else(|| named_builtin(&name))
        .or_else(|| extensions().find_map(extension_builtin))
        .unwrap_or(builtin!("default"))
}

pub(super) fn language_path(language: &str) -> String {
    let normalized = language.to_lowercase();
    if normalized == "dockerfile" {
        return "Dockerfile".into();
    }
    let extension = match normalized.as_str() {
        "bash" => "sh",
        "csharp" => "cs",
        "elixir" => "ex",
        "haskell" => "hs",
        "javascript" => "js",
        "kotlin" => "kt",
        "markdown" => "md",
        "plaintext" => "txt",
        "powershell" => "ps1",
        "python" => "py",
        "ruby" => "rb",
        "rust" => "rs",
        "shell" => "sh",
        "shellscript" => "sh",
        "typescript" => "ts",
        "yaml" => "yml",
        extension => extension,
    };
    format!("file.{extension}")
}
fn mime_path(mime: &str) -> Option<&'static str> {
    Some(match mime {
        "image/png" => "file.png",
        "image/jpeg" => "file.jpg",
        "image/gif" => "file.gif",
        "image/webp" => "file.webp",
        "application/pdf" => "file.pdf",
        "application/zip" => "file.zip",
        "application/vnd.sqlite3" => "file.sqlite",
        "text/x-python" => "file.py",
        "text/javascript" => "file.js",
        "text/x-ruby" => "file.rb",
        "text/x-shellscript" => "file.sh",
        _ => return None,
    })
}
fn named_override(key: &str) -> Option<Resolution> {
    Some(match key {
        "package.json" => Resolution::remapped("file-tree-builtin-npm"),
        ".oxfmtrc.json" | ".oxfmtrc.jsonc" | ".oxlintrc.jsonc" | "oxfmt.config.mts"
        | "oxfmt.config.ts" | "oxlint.config.mts" | "oxlint.config.ts" => {
            Resolution::remapped("file-tree-builtin-oxc")
        }
        "tsconfig.json" => Resolution::remapped("file-tree-builtin-typescript"),
        "agents.md" => Resolution::remapped("t3-file-icon-agents"),
        "mix.lock" => Resolution::remapped("t3-file-icon-elixir"),
        "pnpm-lock.yaml"
        | "pnpm-lock.yml"
        | "pnpm-workspace.yaml"
        | "pnpm-workspace.yml"
        | "pnpmfile.cjs"
        | "pnpmfile.js" => Resolution::remapped("t3-file-icon-pnpm"),
        "rolldown.config.cjs"
        | "rolldown.config.cts"
        | "rolldown.config.js"
        | "rolldown.config.mjs"
        | "rolldown.config.mts"
        | "rolldown.config.ts" => Resolution::remapped("t3-file-icon-rolldown"),
        "vitest.config.cjs"
        | "vitest.config.cts"
        | "vitest.config.js"
        | "vitest.config.mjs"
        | "vitest.config.mts"
        | "vitest.config.ts"
        | "vitest.workspace.js"
        | "vitest.workspace.mjs"
        | "vitest.workspace.mts"
        | "vitest.workspace.ts" => Resolution::remapped("t3-file-icon-vitest"),
        _ => return None,
    })
}
fn extension_override(key: &str) -> Option<Resolution> {
    Some(match key {
        "heic" | "heif" => Resolution::remapped("file-tree-builtin-image"),
        "cs" | "csx" => Resolution::remapped("t3-file-icon-csharp"),
        "dart" => Resolution::remapped("t3-file-icon-dart"),
        "diff" | "patch" => Resolution::remapped("t3-file-icon-diff"),
        "ex" | "exs" => Resolution::remapped("t3-file-icon-elixir"),
        "epub" => Resolution::remapped("t3-file-icon-epub"),
        "hs" | "lhs" => Resolution::remapped("t3-file-icon-haskell"),
        "java" => Resolution::remapped("t3-file-icon-java"),
        "spec.js" | "spec.jsx" | "test.js" | "test.jsx" => {
            Resolution::remapped("t3-file-icon-javascript-test")
        }
        "kt" | "kts" => Resolution::remapped("t3-file-icon-kotlin"),
        "lua" | "luau" => Resolution::remapped("t3-file-icon-lua"),
        "m" | "mm" => Resolution::remapped("t3-file-icon-objc"),
        "pdf" => Resolution::remapped("t3-file-icon-pdf"),
        "php" => Resolution::remapped("t3-file-icon-php"),
        "ps1" | "psd1" | "psm1" => Resolution::remapped("t3-file-icon-powershell"),
        "r" => Resolution::remapped("t3-file-icon-r"),
        "scala" => Resolution::remapped("t3-file-icon-scala"),
        "odp" | "ppt" | "pptx" => Resolution::remapped("t3-file-icon-slides"),
        "csv" | "ods" | "tsv" | "xls" | "xlsx" => Resolution::remapped("t3-file-icon-spreadsheet"),
        "toml" => Resolution::remapped("t3-file-icon-toml"),
        "spec.ts" | "spec.tsx" | "test.ts" | "test.tsx" => {
            Resolution::remapped("t3-file-icon-typescript-test")
        }
        "avi" | "m4v" | "mkv" | "mov" | "mp4" | "ogv" | "webm" => {
            Resolution::remapped("t3-file-icon-video")
        }
        "doc" | "docx" | "odt" | "rtf" => Resolution::remapped("t3-file-icon-word"),
        "xml" | "xsd" | "xsl" | "xslt" => Resolution::remapped("t3-file-icon-xml"),
        _ => return None,
    })
}
fn named_builtin(key: &str) -> Option<Resolution> {
    Some(match key {
        ".babelrc" | ".babelrc.json" | "babel.config.cjs" | "babel.config.js"
        | "babel.config.json" | "babel.config.mjs" => builtin!("babel"),
        ".bash_profile" | ".bashrc" | ".zprofile" | ".zshenv" | ".zshrc" => builtin!("bash"),
        "biome.json" | "biome.jsonc" => builtin!("biome"),
        "bootstrap.bundle.js"
        | "bootstrap.bundle.min.js"
        | "bootstrap.css"
        | "bootstrap.js"
        | "bootstrap.min.css"
        | "bootstrap.min.js" => builtin!("bootstrap"),
        ".browserslistrc" => builtin!("browserslist"),
        "bun.lock" | "bun.lockb" | "bunfig.toml" => builtin!("bun"),
        "claude.md" => builtin!("claude"),
        ".dockerignore"
        | "compose.yaml"
        | "compose.yml"
        | "docker-compose.override.yml"
        | "docker-compose.yaml"
        | "docker-compose.yml"
        | "dockerfile" => builtin!("docker"),
        ".eslintignore" | ".eslintrc" | ".eslintrc.cjs" | ".eslintrc.js" | ".eslintrc.json"
        | ".eslintrc.yaml" | ".eslintrc.yml" | "eslint.config.cjs" | "eslint.config.js"
        | "eslint.config.mjs" | "eslint.config.mts" | "eslint.config.ts" => builtin!("eslint"),
        ".gitattributes" | ".gitignore" | ".gitkeep" | ".gitmodules" => builtin!("git"),
        "readme.md" => builtin!("markdown"),
        "next.config.js" | "next.config.mjs" | "next.config.mts" | "next.config.ts" => {
            builtin!("nextjs")
        }
        ".oxlintrc.json" => builtin!("oxc"),
        ".postcssrc" | ".postcssrc.json" | ".postcssrc.yaml" | ".postcssrc.yml"
        | "postcss.config.cjs" | "postcss.config.js" | "postcss.config.mjs"
        | "postcss.config.ts" => builtin!("postcss"),
        ".prettierignore"
        | ".prettierrc"
        | ".prettierrc.cjs"
        | ".prettierrc.js"
        | ".prettierrc.json"
        | ".prettierrc.mjs"
        | ".prettierrc.toml"
        | ".prettierrc.yaml"
        | ".prettierrc.yml"
        | "prettier.config.cjs"
        | "prettier.config.js"
        | "prettier.config.mjs" => builtin!("prettier"),
        "gemfile" | "rakefile" => builtin!("ruby"),
        ".stylelintignore"
        | ".stylelintrc"
        | ".stylelintrc.cjs"
        | ".stylelintrc.js"
        | ".stylelintrc.json"
        | ".stylelintrc.mjs"
        | ".stylelintrc.yaml"
        | ".stylelintrc.yml"
        | "stylelint.config.cjs"
        | "stylelint.config.js"
        | "stylelint.config.mjs" => builtin!("stylelint"),
        "svgo.config.cjs" | "svgo.config.js" | "svgo.config.mjs" | "svgo.config.ts" => {
            builtin!("svgo")
        }
        "tailwind.config.cjs"
        | "tailwind.config.js"
        | "tailwind.config.mjs"
        | "tailwind.config.ts" => builtin!("tailwind"),
        ".terraform.lock.hcl" => builtin!("terraform"),
        "vite.config.js" | "vite.config.mjs" | "vite.config.mts" | "vite.config.ts" => {
            builtin!("vite")
        }
        "webpack.config.babel.js"
        | "webpack.config.cjs"
        | "webpack.config.js"
        | "webpack.config.mjs"
        | "webpack.config.ts" => builtin!("webpack"),
        _ => return None,
    })
}
fn extension_builtin(key: &str) -> Option<Resolution> {
    Some(match key {
        "astro" => builtin!("astro"),
        "bash" | "csh" | "fish" | "ksh" | "sh" | "zsh" => builtin!("bash"),
        "c" | "h" => builtin!("c"),
        "cc" | "cpp" | "cxx" | "hh" | "hpp" | "hxx" | "inl" | "mm" => builtin!("cpp"),
        "css" | "less" | "postcss" | "styl" => builtin!("css"),
        "db" | "sql" | "sqlite" | "sqlite3" => builtin!("database"),
        "eot" | "otf" | "ttf" | "woff" | "woff2" => builtin!("font"),
        "go" => builtin!("go"),
        "gql" | "graphql" => builtin!("graphql"),
        "htm" | "html" | "xhtml" => builtin!("html"),
        "avif" | "bmp" | "gif" | "icns" | "ico" | "jpeg" | "jpg" | "png" | "tif" | "tiff"
        | "webp" => builtin!("image"),
        "cjs" | "js" | "mjs" => builtin!("javascript"),
        "json" | "json5" | "jsonc" | "jsonl" => builtin!("json"),
        "markdown" | "md" | "mdx" | "mdx.tsx" => builtin!("markdown"),
        "mcp" => builtin!("mcp"),
        "py" | "pyi" | "pyw" | "pyx" => builtin!("python"),
        "jsx" | "tsx" => builtin!("react"),
        "erb" | "gemspec" | "rake" | "rb" => builtin!("ruby"),
        "rs" => builtin!("rust"),
        "sass" | "scss" => builtin!("sass"),
        "svelte" => builtin!("svelte"),
        "svg" => builtin!("svg"),
        "swift" => builtin!("swift"),
        "csv" | "ods" | "tsv" | "xls" | "xlsx" => builtin!("table"),
        "tf" | "tfstate" | "tfvars" => builtin!("terraform"),
        "cfg" | "conf" | "editorconfig" | "env" | "env.development" | "env.local"
        | "env.production" | "ini" | "log" | "rst" | "rtf" | "txt" => builtin!("text"),
        "cts" | "mts" | "ts" => builtin!("typescript"),
        "code-workspace" => builtin!("vscode"),
        "vue" => builtin!("vue"),
        "wasm" | "wast" | "wat" => builtin!("wasm"),
        "yaml" | "yml" => builtin!("yml"),
        "zig" => builtin!("zig"),
        "7z" | "bz2" | "gz" | "jar" | "rar" | "tar" | "tgz" | "war" | "xz" | "zip" => {
            builtin!("zip")
        }
        _ => return None,
    })
}
pub(super) fn token_colors(name: &str) -> Option<(u32, u32)> {
    Some(match name {
        "mcp" | "prettier" | "table" => (0x17a5af, 0x64d1db),
        "bash" | "markdown" | "svgo" | "vue" => (0x199f43, 0x5ecc71),
        "biome" | "c" | "cpp" | "docker" | "python" | "typescript" | "vscode" | "webpack" => {
            (0x1a85d4, 0x69b1ff)
        }
        "go" | "oxc" | "react" | "tailwind" => (0x1ca1c7, 0x68cdf2),
        "bun" => (0x594c5b, 0x79697b),
        "bootstrap" | "css" | "eslint" | "terraform" | "wasm" => (0x693acf, 0x9d6afb),
        "default" | "nextjs" | "stylelint" | "text" => (0x84848a, 0xadadb1),
        "astro" | "database" | "vite" => (0xa631be, 0xd568ea),
        "graphql" | "image" | "sass" => (0xd32a61, 0xff678d),
        "claude" | "html" | "json" | "rust" | "svg" | "swift" | "zig" | "zip" => {
            (0xd47628, 0xffa359)
        }
        "npm" | "postcss" | "ruby" | "svelte" | "yml" => (0xd52c36, 0xff6762),
        "babel" | "browserslist" | "javascript" => (0xd5a910, 0xffd452),
        "git" => (0xff8c5b, 0xd5512f),
        _ => return None,
    })
}
pub(super) fn symbol_colors(name: &str) -> Option<(u32, u32)> {
    Some(match name {
        "t3-file-icon-diff" | "t3-file-icon-spreadsheet" | "t3-file-icon-vitest" => {
            (0x199f43, 0x5ecc71)
        }
        "t3-file-icon-lua" | "t3-file-icon-powershell" | "t3-file-icon-r" | "t3-file-icon-word" => {
            (0x1a85d4, 0x69b1ff)
        }
        "t3-file-icon-dart" => (0x1ca1c7, 0x68cdf2),
        "t3-file-icon-epub" | "t3-file-icon-haskell" | "t3-file-icon-php" => (0x693acf, 0x9d6afb),
        "t3-file-icon-toml" => (0x84848a, 0xadadb1),
        "t3-file-icon-video" => (0xa631be, 0xa631be),
        "t3-file-icon-csharp" | "t3-file-icon-elixir" => (0xa631be, 0xd568ea),
        "t3-file-icon-kotlin" => (0xd32a61, 0xff678d),
        "t3-file-icon-java" | "t3-file-icon-pnpm" | "t3-file-icon-slides" | "t3-file-icon-xml" => {
            (0xd47628, 0xffa359)
        }
        "t3-file-icon-javascript-test"
        | "t3-file-icon-pdf"
        | "t3-file-icon-scala"
        | "t3-file-icon-typescript-test" => (0xd52c36, 0xff6762),
        "t3-file-icon-objc" | "t3-file-icon-rolldown" => (0xd5512f, 0xff8c5b),
        _ => return None,
    })
}
