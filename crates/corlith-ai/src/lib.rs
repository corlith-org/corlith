//! AI assistance for plugin authors.
//!
//! * [`ModelProvider`] is the provider-neutral interface every other part of the crate uses;
//!   [`AnthropicProvider`] implements it over the Anthropic Messages API and
//!   [`OpenAiCompatibleProvider`] over the chat-completions API that OpenAI and most
//!   self-hosted model servers speak. [`provider_from_settings`] picks one from `ai`
//!   settings. Turns can be streamed ([`ModelProvider::complete_streaming`]).
//! * [`ModelGateway`] is the only way to a provider: it holds every request to the site's data
//!   policy and counts its tokens ([`gateway`]).
//! * [`PluginAssistant::draft`] turns a [`PluginBrief`] into a [`PluginDraft`] through a
//!   validate-and-repair loop of [`DraftCheck`]s. It never installs or enables anything, and
//!   lists requested capabilities separately for an administrator's consent.
//! * [`site_assistant`]: one turn of the site-owner assistant, in which a model reads a site
//!   through tools and drafts the steps of a plan. It changes nothing.
//! * [`policy`]: code produced by a model is untrusted input. A draft is source files plus
//!   declared dependencies from an allow-list; `Cargo.toml` and `Cargo.lock` are generated
//!   ([`build_tree`]), and every file is checked ([`verify_draft`]) on every path.
//! * [`write_draft`] (and [`write_draft_async`]) materializes a checked draft on disk without
//!   escaping the target directory; [`read_draft_dir`] reads one back for the build command.
//! * [`limits`]: every model reply is bounded in size, tool calls and time.
//! * [`qualification`] checks that a model can author plugins before the improvement
//!   pipeline may use it.
//! * `testing` (feature `testing`) offers a scripted `MockProvider` for tests.

pub mod anthropic;
mod assistant;
mod draft;
mod factory;
pub mod gateway;
pub mod limits;
pub mod openai;
pub mod paths;
pub mod policy;
mod prompt;
mod prompted;
mod provider;
pub mod qualification;
mod read;
pub mod retry;
mod schema;
pub mod site_assistant;
mod site_data;
pub mod source;
mod sse;
mod write;

#[cfg(any(test, feature = "testing"))]
pub mod testing;

pub use crate::anthropic::AnthropicProvider;
pub use crate::assistant::{AssistantConfig, DraftProgress, PluginAssistant};
pub use crate::draft::{
    BuildCheck, CapabilityChanges, CapabilityCheck, CapabilityRequest, Diagnostic, DraftCheck,
    MANIFEST_FILE, ManifestCheck, PathCheck, PluginBrief, PluginDraft, PluginSource,
    REQUIRED_FILES, Severity, SizeCheck,
};
pub use crate::factory::{is_configured, provider_from_settings};
pub use crate::gateway::{CheckedRequest, ModelGateway, TokenMeter, Unmetered};
pub use crate::openai::OpenAiCompatibleProvider;
pub use crate::policy::{
    ALLOWED_DEPENDENCIES, AllowedDependency, BuildTree, DependencyRequest, SDK_CRATE, build_tree,
    verify_draft,
};
pub use crate::prompt::SUBMIT_TOOL;
pub use crate::provider::{
    Completion, CompletionRequest, ContentBlock, Message, ModelProvider, Role, StopReason,
    StreamEvent, StreamSink, ToolDefinition, Usage,
};
pub use crate::qualification::{QualificationReport, qualify};
pub use crate::read::read_draft_dir;
pub use crate::retry::RetryPolicy;
pub use crate::site_data::SiteData;
pub use crate::write::{WriteOptions, write_draft, write_draft_async};
