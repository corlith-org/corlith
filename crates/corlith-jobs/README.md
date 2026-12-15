# corlith-jobs

Durable background jobs and schedules in the application database (all four backends).
See the crate documentation and `docs/ARCHITECTURE.md`, "Background jobs".

## What the kernel must do

The crate enforces what it can by type (producers cannot be built from strings, grants are
fixed at minting, a producer only works with the jobs system whose mint made it, core types
are never enqueueable by packages). What remains for the caller:

1. Call `Jobs::builder(db).build()` once per process, keep the returned `ProducerMint` in
   the host and never hand it (or a way to mint) to modules' or packages' code.
2. Mint each module's producer with exactly the `Grants` it needs (`corlith_mail::grants()`
   for mail), and each package's producer from the package's **verified** id with only
   package types it declared.
3. Register every type packages may enqueue with `register_package_type`, everything else
   with `register`.
4. Apply `corlith_jobs::SCHEMA`; start a `Worker` serving `default`, `mail` and
   `packages`; `shutdown()` it on exit; let it run recovery, schedules and pruning (or call
   `recover_expired`, `run_schedules` and `prune` on a schedule).
5. Pass a `Retention` to pruning (the default keeps at most 10,000 succeeded jobs per type).
6. Handlers must be idempotent (delivery is at least once) and must perform side effects
   that must not repeat through `JobContext::claim_effect`; they must await regularly
   (a blocking loop cannot be stopped by the timeout or lease-loss abort).
7. Never enable the `testing` feature in production builds.
8. Classify the `job.*` and `schedule.fired` hooks for the plugin hook policy.
