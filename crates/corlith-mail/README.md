# corlith-mail

Outbound mail: message model, templates, SMTP/log transports, durable delivery through
`corlith-jobs`, per-class budgets, suppression, and (feature `auth`) the self-service
account requests. See `docs/ARCHITECTURE.md`, "Mail".

## What the kernel must do

1. Mint the mail producers with `corlith_mail::grants()` (`Mailer::new` and
   `AccountRequests::new` refuse a producer without the mail job types).
2. Serve sign-up and password reset **only** through `AccountRequests`; never call
   `UserService::request_*` on the request path (that sends nothing and reintroduces T12).
   Plug `MailNotifier` into `UserService::with_self_service`.
3. Pass the **real peer address** as the client (`Option<IpAddr>`): resolve it behind a
   trusted proxy first, never from a header the site does not control. `None` puts the
   request with every other address-less client in one shared allowance.
4. Answer `RequestOutcome::Throttled` exactly like `Accepted` towards the client apart
   from the retry hint (it is address-independent by construction).
5. Send mail a client's request causes (contact forms, invitations) with
   `Mailer::send_for(&ClientKey::from_ip(peer), email)`; `send`/`send_in` are for mail the
   site decides to send itself.
6. Configure `[mail]` from `MailSettings` and `validate(production)` it; keep the default
   per-class budgets unless measured otherwise (`admission_global` must stay at least four
   times `admission_per_client` and twice `admission_per_network`; past the global ceiling a
   request is admitted against a one-per-address-and-hour allowance, never refused outright).
7. Apply `corlith_jobs::SCHEMA` then `corlith_mail::SCHEMA`, and run a worker serving the
   `mail` queue; prune with a `Retention` (sent mail jobs are kept an hour).
