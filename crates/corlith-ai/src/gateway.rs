//! **The one way to a model** (ARCHITECTURE "Agents as principals", "The data policy"): every
//! request to a [`ModelProvider`] passes a [`ModelGateway`], which holds it to the site's data
//! policy and counts its tokens. The compiler sees to it: a provider takes a [`CheckedRequest`],
//! and only this module can make one, so a caller that would go round the gateway does not build.
//!
//! * **The policy.** A request states which classes of site data are in it
//!   ([`CompletionRequest::data`]), by the constructor its data came through
//!   ([`crate::SiteData`]); one that states nothing is refused. What a provider may receive is a
//!   part of the [`ModelSource`] it is made from: for the provider of `[ai]` itself
//!   `ai.data.outside` or, when `ai.self_hosted` says that it is the site's own,
//!   `ai.data.self_hosted`; for a named one its own list `ai.providers.NAME.data`, and nothing
//!   without one. One class that is not allowed refuses the whole request, before anything is
//!   sent, naming the setting, the class and the provider. The gateway cannot recognise data: a
//!   request is judged by what its maker says is in it.
//! * **One provider.** A gateway leads to the provider chosen for its user ([`ModelGateway::open`])
//!   and to no other: a refusal, a failure or a missing key is never answered by asking another.
//! * **The tokens.** Before a request is sent, the most it can cost is reserved with the
//!   [`TokenMeter`]; what the provider reports as unused is given back. A request that failed, was
//!   dropped half way or whose provider reported no usage keeps its reservation: what it cost is
//!   not known, and it is never counted as nothing. The meter believes the provider: one that
//!   reports less than a turn cost has the rest given back, and where a provider runs a refused
//!   turn again on another model inside one request, a turn can cost more than was reserved. The
//!   reservation bounds what an agent asks for; what is paid is bounded with the provider.

use std::fmt;
use std::ops::Deref;
use std::sync::Arc;

use async_trait::async_trait;
use corlith_core::settings::{AiProvider, AiSettings, DataClass, ModelSource, ModelUser};
use corlith_core::{Error, Result, Text, msg};
use uuid::Uuid;

use crate::factory::provider_of;
use crate::provider::{Completion, CompletionRequest, ContentBlock, ModelProvider, StreamSink};

/// A request the gateway let through. Nothing else makes one, and a [`ModelProvider`] takes
/// nothing else.
#[derive(Debug, Clone, PartialEq)]
pub struct CheckedRequest(CompletionRequest);

impl CheckedRequest {
    /// `request`, unchecked: tests of a provider by itself (`testing` feature only).
    #[cfg(any(test, feature = "testing"))]
    pub fn testing(request: CompletionRequest) -> Self {
        Self(request)
    }

    pub fn into_inner(self) -> CompletionRequest {
        self.0
    }
}

impl Deref for CheckedRequest {
    type Target = CompletionRequest;

    fn deref(&self) -> &CompletionRequest {
        &self.0
    }
}

/// Where requests go, as the policy sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Destination {
    /// The provider and its host, for people; a named one's name first.
    pub name: String,
    /// The operator says that the provider of `[ai]` is the site's own (`ai.self_hosted`). Never
    /// said of a named one, whose list alone counts.
    pub self_hosted: bool,
    /// The setting that lists what it may receive.
    pub setting: String,
    /// The classes it may receive.
    pub allowed: Vec<DataClass>,
    /// Where requests go, whole: its name, its interface and its address. Two destinations that
    /// differ in any of these differ here.
    pub address: String,
}

impl Destination {
    pub fn of(source: &ModelSource) -> Self {
        let connection = source.connection();
        let api = match connection.provider {
            AiProvider::Anthropic => "anthropic",
            AiProvider::OpenaiCompatible => "openai_compatible",
        };
        let reached = match connection.base_host() {
            Some(host) => format!("{api} at {host}"),
            None => api.to_owned(),
        };
        Self {
            address: format!(
                "{}\n{api}\n{}",
                source.name().unwrap_or_default(),
                connection.base_url().unwrap_or_default()
            ),
            name: match source.name() {
                Some(name) => format!("{name} ({reached})"),
                None => reached,
            },
            self_hosted: connection.self_hosted,
            setting: source.data_setting(),
            allowed: source.may_receive().to_vec(),
        }
    }
}

/// Tokens reserved for one request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct Reservation {
    holder: Option<(Uuid, i64)>,
    tokens: u64,
}

impl Reservation {
    /// For a caller that has no budget: nothing was reserved.
    pub fn free() -> Self {
        Self {
            holder: None,
            tokens: 0,
        }
    }

    /// `tokens` of `holder`'s budget, taken from the window that began at `window`.
    pub fn of(holder: Uuid, tokens: u64, window: i64) -> Self {
        Self {
            holder: Some((holder, window)),
            tokens,
        }
    }

    /// Whose budget it was taken from, and from which window.
    pub fn holder(&self) -> Option<(Uuid, i64)> {
        self.holder
    }
}

/// Counts the tokens of whoever a request is made for.
#[async_trait]
pub trait TokenMeter: fmt::Debug + Send + Sync {
    /// Take `tokens` from the budget of whoever this work is for, or refuse
    /// ([`Error::RateLimited`]) and say when to come back.
    async fn reserve(&self, tokens: u64) -> Result<Reservation>;

    /// Give back `unused` of what `reservation` took.
    async fn give_back(&self, reservation: Reservation, unused: u64);
}

/// No budget: the operator's own commands.
#[derive(Debug, Clone, Copy, Default)]
pub struct Unmetered;

#[async_trait]
impl TokenMeter for Unmetered {
    async fn reserve(&self, _: u64) -> Result<Reservation> {
        Ok(Reservation::free())
    }

    async fn give_back(&self, _: Reservation, _: u64) {}
}

/// The way to one provider (see the module documentation).
#[derive(Clone)]
pub struct ModelGateway {
    provider: Arc<dyn ModelProvider>,
    destination: Destination,
    meter: Arc<dyn TokenMeter>,
}

impl fmt::Debug for ModelGateway {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ModelGateway")
            .field("destination", &self.destination)
            .field("meter", &self.meter)
            .finish_non_exhaustive()
    }
}

impl ModelGateway {
    /// The way to the provider the settings name for `user`, under that provider's own policy, its
    /// tokens counted by `meter`; none when that provider is not configured. `given` stands in for
    /// the provider the settings describe (tests), under the same policy.
    pub fn open(
        settings: &AiSettings,
        user: ModelUser,
        given: Option<Arc<dyn ModelProvider>>,
        meter: Arc<dyn TokenMeter>,
    ) -> Result<Option<Self>> {
        Self::to(&settings.source_for(user)?, given, meter)
    }

    /// The way to the provider of `source`, as [`Self::open`] makes it.
    pub fn to(
        source: &ModelSource,
        given: Option<Arc<dyn ModelProvider>>,
        meter: Arc<dyn TokenMeter>,
    ) -> Result<Option<Self>> {
        let provider = match given {
            Some(provider) => provider,
            None if !crate::is_configured(source.connection()) => return Ok(None),
            None => provider_of(source)?,
        };
        Ok(Some(Self {
            provider,
            destination: Destination::of(source),
            meter,
        }))
    }

    /// The way to `provider` under the policy of `[ai]` itself in `settings` (`testing` feature
    /// only: outside of tests a provider and its policy come from one [`ModelSource`]).
    #[cfg(any(test, feature = "testing"))]
    pub fn new(
        provider: Arc<dyn ModelProvider>,
        settings: &AiSettings,
        meter: Arc<dyn TokenMeter>,
    ) -> Self {
        Self {
            provider,
            destination: Destination::of(&settings.own_source()),
            meter,
        }
    }

    /// The way to `provider` under the default settings, unmetered (`testing` feature only).
    #[cfg(any(test, feature = "testing"))]
    pub fn testing(provider: Arc<dyn ModelProvider>) -> Self {
        Self::new(provider, &AiSettings::default(), Arc::new(Unmetered))
    }

    /// The same way with `wrap`'s provider around this one's, which sees only requests let
    /// through (the qualification suite's count).
    pub(crate) fn wrapped<P: ModelProvider + 'static>(
        &self,
        wrap: impl FnOnce(Arc<dyn ModelProvider>) -> Arc<P>,
    ) -> (Self, Arc<P>) {
        let provider = wrap(Arc::clone(&self.provider));
        let wrapped = Self {
            provider: Arc::<P>::clone(&provider),
            ..self.clone()
        };
        (wrapped, provider)
    }

    /// Where requests go ([`Destination::address`]).
    pub fn address(&self) -> &str {
        &self.destination.address
    }

    /// Whether the policy lets this provider receive `class` (for offering only what can be
    /// sent; every request is judged again).
    pub fn may_receive(&self, class: DataClass) -> bool {
        self.destination.allowed.contains(&class)
    }

    /// Run one model turn ([`ModelProvider::complete`]), if the policy and the budget allow it.
    pub async fn complete(&self, request: CompletionRequest) -> Result<Completion> {
        let (request, reserved) = self.admit(request).await?;
        let completion = self.provider.complete(request).await?;
        self.settle(reserved, &completion).await;
        Ok(completion)
    }

    /// Run one model turn, reporting text as it comes ([`ModelProvider::complete_streaming`]), if
    /// the policy and the budget allow it.
    pub async fn complete_streaming(
        &self,
        request: CompletionRequest,
        sink: StreamSink<'_>,
    ) -> Result<Completion> {
        let (request, reserved) = self.admit(request).await?;
        let completion = self.provider.complete_streaming(request, sink).await?;
        self.settle(reserved, &completion).await;
        Ok(completion)
    }

    async fn admit(&self, request: CompletionRequest) -> Result<(CheckedRequest, Reservation)> {
        let allowed = &self.destination.allowed;
        let Some(classes) = request.data.classes() else {
            tracing::warn!(
                provider = %self.destination.name,
                "a model request that does not state its data was refused"
            );
            return Err(Error::access_denied(
                Text::from(msg!("core-model-data-unstated")).current(),
            ));
        };
        if let Some(refused) = classes.iter().find(|class| !allowed.contains(class)) {
            tracing::warn!(
                class = refused.as_str(),
                provider = %self.destination.name,
                setting = %self.destination.setting,
                "a model request was refused by the data policy"
            );
            return Err(Error::access_denied(
                Text::from(msg!(
                    "core-model-data-refused",
                    class = refused.as_str(),
                    provider = self.destination.name.as_str(),
                    setting = self.destination.setting.as_str()
                ))
                .current(),
            ));
        }
        let reserved = self.meter.reserve(most(&request)).await?;
        Ok((CheckedRequest(request), reserved))
    }

    async fn settle(&self, reserved: Reservation, completion: &Completion) {
        let usage = completion.usage;
        // A provider that reports no count of one side does not say what the turn cost.
        if reserved.holder.is_none() || usage.input_tokens == 0 || usage.output_tokens == 0 {
            return;
        }
        let cost = usage.input_tokens.saturating_add(usage.output_tokens);
        let unused = reserved.tokens.saturating_sub(cost);
        if unused > 0 {
            self.meter.give_back(reserved, unused).await;
        }
    }
}

/// The most tokens `request` can cost: a token stands for at least one byte, so the bytes of all it
/// carries (and some for what the provider puts around each part), and what it may answer.
pub(crate) fn most(request: &CompletionRequest) -> u64 {
    const AROUND: usize = 32;
    let blocks = request.messages.iter().flat_map(|message| &message.content);
    let bytes = request.system.len()
        + blocks
            .map(|block| {
                AROUND
                    + match block {
                        ContentBlock::Text { text } => text.len(),
                        ContentBlock::ToolUse { id, name, input } => {
                            id.len() + name.len() + input.to_string().len()
                        }
                        ContentBlock::ToolResult {
                            tool_use_id,
                            content,
                            ..
                        } => tool_use_id.len() + content.len(),
                        ContentBlock::Opaque(value) => value.to_string().len(),
                    }
            })
            .sum::<usize>()
        + request
            .tools
            .iter()
            .map(|tool| {
                AROUND
                    + tool.name.len()
                    + tool.description.len()
                    + tool.input_schema.to_string().len()
            })
            .sum::<usize>();
    u64::try_from(bytes)
        .unwrap_or(u64::MAX)
        .saturating_add(u64::from(request.max_tokens))
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use corlith_core::settings::{AiDataSettings, AiProviderSettings};

    use super::*;
    use crate::SiteData;
    use crate::provider::{Message, Usage};
    use crate::testing::{MockProvider, text_reply};

    fn request(data: Vec<DataClass>) -> CompletionRequest {
        CompletionRequest {
            system: "s".repeat(100),
            messages: vec![Message::user(vec![ContentBlock::text("t".repeat(200))])],
            tools: vec![],
            max_tokens: 50,
            data: SiteData::testing(data),
        }
    }

    fn settings(self_hosted: bool) -> AiSettings {
        AiSettings {
            provider: AiProvider::OpenaiCompatible,
            base_url: Some("http://127.0.0.1:8000/v1".into()),
            self_hosted,
            ..AiSettings::default()
        }
    }

    fn gateway(mock: &Arc<MockProvider>, settings: &AiSettings) -> ModelGateway {
        ModelGateway::new(mock.clone(), settings, Arc::new(Unmetered))
    }

    /// By default unpublished content and personal data go to no provider and configuration to
    /// none outside, on either way of asking, and nothing is sent; an address on this machine is
    /// no proof that a provider is the site's own.
    #[tokio::test]
    async fn what_the_defaults_deny_is_not_sent() {
        for self_hosted in [false, true] {
            let settings = settings(self_hosted);
            for class in DataClass::ALL {
                let mock = Arc::new(MockProvider::new().then(Ok(text_reply("a"))));
                let way = gateway(&mock, &settings);
                let denied = match class {
                    DataClass::UnpublishedContent | DataClass::PersonalData => true,
                    DataClass::Configuration => !self_hosted,
                    DataClass::PublishedContent | DataClass::PackageSource => false,
                };
                // Beside a class that is allowed: one denied refuses the whole.
                let asked = request(vec![DataClass::PublishedContent, class]);
                let streamed = way
                    .complete_streaming(asked.clone(), &mut |_| {})
                    .await
                    .map(drop);
                assert_eq!(streamed.is_err(), denied, "{class:?} {self_hosted}");
                assert_eq!(mock.requests().len(), usize::from(!denied));
                if let Err(error) = streamed {
                    let text = error.to_string();
                    let setting = way.destination.setting.as_str();
                    for named in [class.as_str(), setting, "127.0.0.1"] {
                        assert!(text.contains(named), "{text} names {named}");
                    }
                    assert!(way.complete(asked).await.is_err());
                    assert!(mock.requests().is_empty(), "nothing is sent");
                }
            }
        }
    }

    /// Each kind of provider goes by its own list.
    #[tokio::test]
    async fn a_self_hosted_provider_can_be_allowed_more() {
        let data = AiDataSettings {
            outside: vec![],
            self_hosted: vec![DataClass::PersonalData],
        };
        for self_hosted in [false, true] {
            let mock = Arc::new(MockProvider::new().then(Ok(text_reply("a"))));
            let settings = AiSettings {
                data: data.clone(),
                ..settings(self_hosted)
            };
            let answer = gateway(&mock, &settings)
                .complete(request(vec![DataClass::PersonalData]))
                .await;
            assert_eq!(answer.is_ok(), self_hosted);
        }
    }

    /// Two named providers with policies that differ, and an open one of `[ai]` itself: each user's
    /// requests are judged by the list of the provider chosen for it alone, and one without a list
    /// is sent nothing of the site.
    #[tokio::test]
    async fn each_named_provider_goes_by_its_own_list() {
        let named = |data: Vec<DataClass>| AiProviderSettings {
            provider: AiProvider::Anthropic,
            api_key: Some("k".into()),
            model: None,
            base_url: None,
            tool_calling: Default::default(),
            timeout_secs: None,
            max_retries: None,
            allow_insecure_http: false,
            data,
        };
        let mut settings = settings(true);
        settings.data = AiDataSettings {
            outside: DataClass::ALL.to_vec(),
            self_hosted: DataClass::ALL.to_vec(),
        };
        settings.providers = [
            ("ours".to_owned(), named(vec![DataClass::Configuration])),
            ("theirs".to_owned(), named(vec![])),
        ]
        .into();
        settings.site_assistant_provider = Some("ours".into());
        settings.plugin_assistant_provider = Some("theirs".into());
        for class in DataClass::ALL {
            for user in ModelUser::ALL {
                let mock = Arc::new(MockProvider::new().then(Ok(text_reply("a"))));
                let way =
                    ModelGateway::open(&settings, user, Some(mock.clone()), Arc::new(Unmetered))
                        .expect("named")
                        .expect("given");
                let may = user == ModelUser::SiteAssistant && class == DataClass::Configuration;
                assert_eq!(way.may_receive(class), may);
                let answer = way.complete(request(vec![class])).await;
                assert_eq!(answer.is_ok(), may, "{user:?} {class:?}");
                assert_eq!(mock.requests().len(), usize::from(may));
                if let Err(error) = answer {
                    let name = settings.chosen(user).expect("chosen");
                    let setting = format!("ai.providers.{name}.data");
                    assert!(error.to_string().contains(&setting), "{error}");
                }
            }
        }
        // What holds nothing of the site goes to either.
        let mock = Arc::new(MockProvider::new().then(Ok(text_reply("a"))));
        let user = ModelUser::PluginAssistant;
        ModelGateway::open(&settings, user, Some(mock), Arc::new(Unmetered))
            .expect("named")
            .expect("given")
            .complete(request(vec![]))
            .await
            .expect("nothing of the site");
    }

    /// A chosen provider without its key is not configured, and one that is not there is an error;
    /// the usable provider of `[ai]` itself takes the place of neither.
    #[test]
    fn nobody_stands_in_for_the_chosen_provider() {
        let mut settings = AiSettings {
            api_key: Some("k".into()),
            site_assistant_provider: Some("other".into()),
            ..AiSettings::default()
        };
        let open = |settings: &AiSettings, user| {
            ModelGateway::open(settings, user, None, Arc::new(Unmetered))
        };
        assert!(open(&settings, ModelUser::SiteAssistant).is_err());
        settings.providers.insert(
            "other".into(),
            serde_json::from_value(serde_json::json!({ "provider": "anthropic" }))
                .expect("settings"),
        );
        let site = open(&settings, ModelUser::SiteAssistant).expect("there");
        assert!(site.is_none(), "{site:?}");
        let own = open(&settings, ModelUser::PluginAssistant).expect("there");
        assert!(own.is_some());
    }

    #[derive(Debug, Default)]
    struct Meter {
        taken: Mutex<Vec<u64>>,
        back: Mutex<Vec<u64>>,
        empty: bool,
    }

    #[async_trait]
    impl TokenMeter for Meter {
        async fn reserve(&self, tokens: u64) -> Result<Reservation> {
            if self.empty {
                return Err(Error::rate_limited("used up", 7));
            }
            self.taken.lock().expect("lock").push(tokens);
            Ok(Reservation::of(Uuid::nil(), tokens, 0))
        }

        async fn give_back(&self, _: Reservation, unused: u64) {
            self.back.lock().expect("lock").push(unused);
        }
    }

    /// The most a request can cost is reserved first and the rest given back; a failure, or a
    /// provider that does not say what it used, gives nothing back; an empty budget sends nothing.
    #[tokio::test]
    async fn tokens_are_reserved_before_and_settled_after() {
        let mut silent = text_reply("b");
        silent.usage = Usage::default();
        let mock = Arc::new(
            MockProvider::new()
                .then(Ok(text_reply("a")))
                .then(Ok(silent))
                .then(Err(Error::internal("failed"))),
        );
        let meter = Arc::new(Meter::default());
        let way = ModelGateway::new(mock.clone(), &settings(false), meter.clone());
        for _ in 0..3 {
            let _ = way.complete(request(vec![])).await;
        }
        let taken = meter.taken.lock().expect("lock").clone();
        assert_eq!(taken.len(), 3);
        assert!(taken[0] >= 350, "all it carries and may answer: {taken:?}");
        // The mock reports 10 and 5.
        assert_eq!(*meter.back.lock().expect("lock"), [taken[0] - 15]);

        let broke = Arc::new(Meter {
            empty: true,
            ..Meter::default()
        });
        let way = ModelGateway::new(mock.clone(), &settings(false), broke);
        let refused = way.complete(request(vec![])).await.expect_err("used up");
        assert!(matches!(refused, Error::RateLimited { retry_after: 7, .. }));
        assert_eq!(mock.requests().len(), 3, "nothing is sent");
    }

    /// A request whose maker does not say what it holds of the site is refused, whatever the
    /// settings allow; one that says it holds nothing goes where nothing is allowed (seventy-second
    /// review BM14).
    #[tokio::test]
    async fn a_request_that_does_not_state_its_data_is_refused() {
        let mut settings = settings(false);
        settings.data.outside = DataClass::ALL.to_vec();
        let mock = Arc::new(MockProvider::new().then(Ok(text_reply("fine"))));
        let unstated = CompletionRequest {
            data: SiteData::default(),
            ..request(vec![])
        };
        let way = gateway(&mock, &settings);
        let refused = way.complete(unstated.clone()).await.expect_err("unstated");
        assert!(matches!(refused, Error::AccessDenied(_)), "{refused}");
        way.complete_streaming(unstated, &mut |_| {})
            .await
            .expect_err("unstated");
        assert!(mock.requests().is_empty(), "nothing is sent");
        settings.data.outside = vec![];
        gateway(&mock, &settings)
            .complete(request(vec![]))
            .await
            .expect("holds nothing of the site");
    }

    /// The assistant says what it sends: the source of the package a draft starts from is package
    /// source, so where that is not allowed nothing is sent; a draft from words alone goes.
    #[tokio::test]
    async fn the_assistant_labels_the_package_it_starts_from() {
        let mut settings = settings(false);
        settings.data.outside = vec![];
        for from_package in [true, false] {
            let mock = Arc::new(MockProvider::new());
            let assistant = crate::PluginAssistant::new(
                gateway(&mock, &settings),
                crate::testing::placeholder_config(),
            );
            let brief = crate::PluginBrief {
                instructions: "Greet".into(),
                existing: from_package.then(|| crate::PluginSource {
                    files: crate::testing::minimal_plugin_files("hello")
                        .into_iter()
                        .collect(),
                }),
                plugin_id: Some("hello".into()),
            };
            let refused = assistant.draft(brief).await.expect_err("no answer");
            let by_policy = refused.to_string().contains("package_source");
            assert_eq!(by_policy, from_package, "{refused}");
            assert_eq!(mock.requests().is_empty(), from_package);
        }
    }
}
