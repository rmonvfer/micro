//! Compatibility facade over [`micro_extensions::plugin`].
//!
//! All plugin manifest, storage, brokered HTTP, OAuth/credential, and entity-link logic now lives
//! in [`micro_extensions::plugin`] so extensions and plugins share a single implementation.

pub use micro_extensions::plugin::auth;
pub use micro_extensions::plugin::fetch;
pub use micro_extensions::plugin::links;
pub use micro_extensions::plugin::manifest;
pub use micro_extensions::plugin::store;

pub use micro_extensions::plugin::scopes_of;
pub use micro_extensions::plugin::AuthStatus;
pub use micro_extensions::plugin::Contributes;
pub use micro_extensions::plugin::Credentials;
pub use micro_extensions::plugin::EntityLink;
pub use micro_extensions::plugin::FetchReply;
pub use micro_extensions::plugin::FetchRequest;
pub use micro_extensions::plugin::Fetcher;
pub use micro_extensions::plugin::HostPolicy;
pub use micro_extensions::plugin::LinkChange;
pub use micro_extensions::plugin::LinkIndex;
pub use micro_extensions::plugin::MethodDescriptor;
pub use micro_extensions::plugin::PendingBrowser;
pub use micro_extensions::plugin::PendingDevice;
pub use micro_extensions::plugin::PluginAuth;
pub use micro_extensions::plugin::PluginManifest;
pub use micro_extensions::plugin::PluginStore;
pub use micro_extensions::plugin::PluginStores;
pub use micro_extensions::plugin::ProviderDescriptor;
pub use micro_extensions::plugin::SettingDefinition;
