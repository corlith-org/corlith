//! The auth schema, in the dialect-neutral DSL of `corlith_db::schema`.
//!
//! * Case-insensitive uniqueness and lookup use `username_folded` / `email_folded`, filled
//!   from Rust (`str::to_lowercase`, full Unicode folding) and compared bytewise, so every
//!   backend agrees on what "the same name" means.
//! * Constraint names are stable on every backend because services map them to field
//!   errors: `users_username_key`, `users_email_key` and `roles_name_key`. Roles are keyed
//!   by a named unique constraint rather than a primary key because MariaDB cannot report a
//!   primary key's name.
//! * Every timestamp is bound from Rust ([`corlith_db::Timestamp`]); nothing defaults to
//!   the server's clock.

use corlith_db::schema::{
    Check, Column, ColumnDefault, ForeignKey, Index, Migration, OnDelete, Sql, Step, Table, Type,
    Unique,
};

use crate::PROVIDER;

const fn text(max: u32) -> Type {
    Type::Text { max: Some(max) }
}

/// `USERNAME_MAX_LEN`; usernames are ASCII, so folding keeps the length.
const USERNAME: Type = text(60);
/// Emails are at most 254 bytes, so at most 254 characters.
const EMAIL: Type = text(254);
/// Full Unicode lowercasing can turn one character into up to three, so the folded address
/// needs 3 × 254; 768 characters of `utf8mb4` are exactly the InnoDB key limit.
const EMAIL_FOLDED: Type = text(768);
/// `Identifier::MAX_LEN`.
const ROLE: Type = text(64);
/// Permission ids are at most 128 characters.
const PERMISSION: Type = text(128);

/// The column of a throttling key; longer keys are stored as a digest (see `throttle`).
pub(crate) const THROTTLE_KEY_MAX: usize = 255;

const USERS: Table = Table::new("users")
    .columns(&[
        Column::new("id", Type::Uuid),
        Column::new("username", USERNAME),
        Column::new("username_folded", USERNAME),
        Column::new("email", EMAIL),
        Column::new("email_folded", EMAIL_FOLDED),
        Column::new("password_hash", Type::Text { max: None }),
        Column::new("status", text(16)).default(ColumnDefault::Text("active")),
        Column::new("created_at", Type::Timestamp),
        Column::new("updated_at", Type::Timestamp),
        Column::new("last_login_at", Type::Timestamp).nullable(),
        // NULL while a self-registration awaits confirmation.
        Column::new("email_verified_at", Type::Timestamp).nullable(),
        // Bumped whenever the password changes; a session remembers the value it was
        // issued under and stops resolving to the user once it differs.
        Column::new("credential_epoch", Type::BigInt).default(ColumnDefault::Int(0)),
    ])
    .primary_key(&["id"])
    .uniques(&[
        Unique::new("users_username_key", &["username_folded"]),
        Unique::new("users_email_key", &["email_folded"]),
    ])
    .checks(&[Check::new(
        "users_status_check",
        // `pending`: a self-registration awaiting confirmation (it cannot log in).
        "status IN ('active', 'blocked', 'pending')",
    )]);

const ROLES: Table = Table::new("roles")
    .columns(&[
        Column::new("name", ROLE),
        Column::new("label", text(128)),
        Column::new("position", Type::Int).default(ColumnDefault::Int(0)),
        // Admin roles hold every permission implicitly; they never have grant rows.
        Column::new("is_admin", Type::Bool).default(ColumnDefault::Bool(false)),
        // Built-in roles: cannot be deleted and their admin flag cannot change.
        Column::new("locked", Type::Bool).default(ColumnDefault::Bool(false)),
    ])
    .uniques(&[Unique::new("roles_name_key", &["name"])]);

const USER_ROLES: Table = Table::new("user_roles")
    .columns(&[
        Column::new("user_id", Type::Uuid),
        Column::new("role", ROLE),
    ])
    .primary_key(&["user_id", "role"])
    .foreign_keys(&[
        ForeignKey::new("user_roles_user_id_fkey", &["user_id"], "users", &["id"])
            .on_delete(OnDelete::Cascade),
        ForeignKey::new("user_roles_role_fkey", &["role"], "roles", &["name"])
            .on_delete(OnDelete::Cascade),
    ]);

/// Roles given until a moment, by whoever `given_by` names (`plugin:<id>`), beside those of
/// `user_roles` and never mixed with them. A row whose `ends_at` has passed gives nothing, whether
/// or not it was deleted yet, and neither does one of an administrator role
/// ([`crate::AccessService`]).
const ROLE_LOANS: Table = Table::new(crate::loan::TABLE)
    .columns(&[
        Column::new("user_id", Type::Uuid),
        Column::new("role", ROLE),
        Column::new("given_by", text(80)),
        Column::new("ends_at", Type::Timestamp),
    ])
    .primary_key(&["user_id", "role", "given_by"])
    .foreign_keys(&[
        ForeignKey::new("role_loans_user_id_fkey", &["user_id"], "users", &["id"])
            .on_delete(OnDelete::Cascade),
        ForeignKey::new("role_loans_role_fkey", &["role"], "roles", &["name"])
            .on_delete(OnDelete::Cascade),
    ]);

const ROLE_PERMISSIONS: Table = Table::new("role_permissions")
    .columns(&[
        Column::new("role", ROLE),
        Column::new("permission", PERMISSION),
    ])
    .primary_key(&["role", "permission"])
    .foreign_keys(&[
        ForeignKey::new("role_permissions_role_fkey", &["role"], "roles", &["name"])
            .on_delete(OnDelete::Cascade),
    ]);

/// Rate-limited attempts (failed logins, sign-up and reset requests), kept for one window.
const LOGIN_ATTEMPTS: Table = Table::new("login_attempts")
    .columns(&[
        Column::new("id", Type::Uuid),
        Column::new("action", text(32)),
        Column::new("identifier", text(THROTTLE_KEY_MAX as u32)),
        // The longest textual IP address (an IPv4-mapped IPv6 address).
        Column::new("ip", text(45)).nullable(),
        Column::new("attempted_at", Type::Timestamp),
    ])
    .primary_key(&["id"]);

/// Single-use tokens. Only a SHA-256 digest (64 hex digits) of the secret is stored.
const USER_TOKENS: Table = Table::new("user_tokens")
    .columns(&[
        Column::new("id", Type::Uuid),
        Column::new("user_id", Type::Uuid),
        Column::new("purpose", text(32)),
        Column::new("token_hash", text(64)),
        Column::new("created_at", Type::Timestamp),
        Column::new("expires_at", Type::Timestamp),
    ])
    .primary_key(&["id"])
    // At most one live token per purpose per user.
    .uniques(&[Unique::new(
        "user_tokens_user_purpose",
        &["user_id", "purpose"],
    )])
    .foreign_keys(&[
        ForeignKey::new("user_tokens_user_id_fkey", &["user_id"], "users", &["id"])
            .on_delete(OnDelete::Cascade),
    ]);

/// The built-in roles. Spelled per dialect only for identifier quoting.
const SEED_ROLES: Step = Step::Raw {
    postgres: Sql::Run(
        r#"INSERT INTO "roles" ("name", "label", "position", "is_admin", "locked") VALUES ('anonymous', 'Anonymous user', 0, FALSE, TRUE), ('authenticated', 'Authenticated user', 1, FALSE, TRUE), ('administrator', 'Administrator', 2, TRUE, TRUE)"#,
    ),
    mysql: Sql::Run(
        "INSERT INTO `roles` (`name`, `label`, `position`, `is_admin`, `locked`) VALUES ('anonymous', 'Anonymous user', 0, FALSE, TRUE), ('authenticated', 'Authenticated user', 1, FALSE, TRUE), ('administrator', 'Administrator', 2, TRUE, TRUE)",
    ),
    sqlite: Sql::Run(
        r#"INSERT INTO "roles" ("name", "label", "position", "is_admin", "locked") VALUES ('anonymous', 'Anonymous user', 0, FALSE, TRUE), ('authenticated', 'Authenticated user', 1, FALSE, TRUE), ('administrator', 'Administrator', 2, TRUE, TRUE)"#,
    ),
};

/// An account's authenticator (two-step sign-in, see `two_step`): at most one in force
/// (`secret`, set once confirmed) and at most one being set up (`pending_secret`). Secrets
/// are stored sealed (AES-256-GCM, bound to the account), never in the clear.
const TWO_STEP_METHODS: Table = Table::new(crate::two_step::METHODS_TABLE)
    .columns(&[
        Column::new("user_id", Type::Uuid),
        Column::new("secret", text(160)).nullable(),
        Column::new("enrolled_at", Type::Timestamp).nullable(),
        // The last time step a code was accepted for: never accepted again (replay).
        Column::new("last_step", Type::BigInt).default(ColumnDefault::Int(0)),
        Column::new("pending_secret", text(160)).nullable(),
        Column::new("pending_at", Type::Timestamp).nullable(),
    ])
    .primary_key(&["user_id"])
    .foreign_keys(&[ForeignKey::new(
        "two_step_methods_user_id_fkey",
        &["user_id"],
        "users",
        &["id"],
    )
    .on_delete(OnDelete::Cascade)]);

/// One-time recovery codes: only a keyed digest (64 hex digits) of each is stored.
const TWO_STEP_RECOVERY_CODES: Table = Table::new(crate::two_step::RECOVERY_TABLE)
    .columns(&[
        Column::new("id", Type::Uuid),
        Column::new("user_id", Type::Uuid),
        Column::new("digest", text(64)),
        Column::new("created_at", Type::Timestamp),
        Column::new("used_at", Type::Timestamp).nullable(),
    ])
    .primary_key(&["id"])
    .uniques(&[Unique::new(
        "two_step_recovery_codes_user_digest",
        &["user_id", "digest"],
    )])
    .foreign_keys(&[ForeignKey::new(
        "two_step_recovery_codes_user_id_fkey",
        &["user_id"],
        "users",
        &["id"],
    )
    .on_delete(OnDelete::Cascade)]);

/// Roles whose members must sign in with two steps (one row per marked role).
const TWO_STEP_ROLES: Table = Table::new(crate::two_step::ROLES_TABLE)
    .columns(&[Column::new("role", ROLE)])
    .primary_key(&["role"])
    .foreign_keys(&[
        ForeignKey::new("two_step_roles_role_fkey", &["role"], "roles", &["name"])
            .on_delete(OnDelete::Cascade),
    ]);

/// Enrolment codes (`two_step::ENROLMENT_TABLE`): at most one per account, a keyed digest
/// (64 hex digits) of it, where it came from (`mail` or `issued`) and until when it works.
const TWO_STEP_ENROLMENT_CODES: Table = Table::new(crate::two_step::ENROLMENT_TABLE)
    .columns(&[
        Column::new("user_id", Type::Uuid),
        Column::new("digest", text(64)),
        Column::new("source", text(16)),
        Column::new("expires_at", Type::Timestamp),
    ])
    .primary_key(&["user_id"])
    .foreign_keys(&[ForeignKey::new(
        "two_step_enrolment_codes_user_id_fkey",
        &["user_id"],
        "users",
        &["id"],
    )
    .on_delete(OnDelete::Cascade)]);

/// The auth schema, for [`corlith_db::Db::migrate`].
pub const SCHEMA: &[Migration] = &[
    CREATE,
    TWO_STEP,
    ENROLMENT_CODES,
    LOANS,
    ADDRESSES,
    UPDATES_OPT_IN,
    UPDATES_OPT_IN_AT,
    UPDATES_OF_THE_CONFIRMED,
];

/// Who never confirmed their address wants no update emails: until sign-ups stopped asking, whoever
/// typed an address chose for its holder, and an administrator could make such an account active
/// (eighty-fourth review).
const UPDATES_OF_THE_CONFIRMED: Migration = Migration::new(
    PROVIDER,
    "0009_updates_of_the_confirmed",
    &[Step::Raw {
        postgres: Sql::Run(CLEAR_UNCONFIRMED_UPDATES),
        mysql: Sql::Run(CLEAR_UNCONFIRMED_UPDATES),
        sqlite: Sql::Run(CLEAR_UNCONFIRMED_UPDATES),
    }],
);
const CLEAR_UNCONFIRMED_UPDATES: &str = "UPDATE users SET updates_opt_in = FALSE, updates_opt_in_at = NULL WHERE email_verified_at IS NULL";

/// Since when the account wants update emails. `NULL`: it wants none, or said so to a version that
/// did not store the time.
const UPDATES_OPT_IN_AT: Migration = Migration::new(
    PROVIDER,
    "0008_updates_opt_in_at",
    &[Step::AddColumn {
        table: "users",
        column: Column::new("updates_opt_in_at", Type::Timestamp).nullable(),
    }],
);

/// Whether the account wants emails about updates of the product and its security. Default off.
/// Nothing sends those messages yet.
const UPDATES_OPT_IN: Migration = Migration::new(
    PROVIDER,
    "0006_updates_opt_in",
    &[Step::AddColumn {
        table: "users",
        column: Column::new("updates_opt_in", Type::Bool).default(ColumnDefault::Bool(false)),
    }],
);

/// What a link that confirms an address is bound to: the address that waits, its folded form
/// (what personal data is found by), and the account's credential epoch. `NULL` for other links.
const ADDRESSES: Migration = Migration::new(
    PROVIDER,
    "0005_token_addresses",
    &[
        Step::AddColumn {
            table: "user_tokens",
            column: Column::new("address", EMAIL).nullable(),
        },
        Step::AddColumn {
            table: "user_tokens",
            column: Column::new("address_folded", EMAIL_FOLDED).nullable(),
        },
        Step::AddColumn {
            table: "user_tokens",
            column: Column::new("credential_epoch", Type::BigInt).nullable(),
        },
    ],
);

/// Roles with an end.
const LOANS: Migration = Migration::new(
    PROVIDER,
    "0004_role_loans",
    &[
        Step::CreateTable(ROLE_LOANS),
        Step::CreateIndex(Index::new("role_loans_role", crate::loan::TABLE, &["role"])),
        Step::CreateIndex(Index::new(
            "role_loans_given_by",
            crate::loan::TABLE,
            &["given_by"],
        )),
    ],
);

/// Enrolment codes: the proof beyond the password before a first authenticator is set up at
/// sign-in (fifteenth review F2).
const ENROLMENT_CODES: Migration = Migration::new(
    PROVIDER,
    "0003_two_step_enrolment_codes",
    &[Step::CreateTable(TWO_STEP_ENROLMENT_CODES)],
);

/// Two-step sign-in: authenticators, recovery codes and the roles that require them.
const TWO_STEP: Migration = Migration::new(
    PROVIDER,
    "0002_two_step",
    &[
        Step::CreateTable(TWO_STEP_METHODS),
        Step::CreateTable(TWO_STEP_RECOVERY_CODES),
        Step::CreateTable(TWO_STEP_ROLES),
    ],
);

const CREATE: Migration = Migration::new(
    PROVIDER,
    "0001_create_auth",
    &[
        Step::CreateTable(USERS),
        Step::CreateTable(ROLES),
        Step::CreateTable(USER_ROLES),
        Step::CreateIndex(Index::new("user_roles_role", "user_roles", &["role"])),
        Step::CreateTable(ROLE_PERMISSIONS),
        Step::CreateIndex(Index::new(
            "role_permissions_permission",
            "role_permissions",
            &["permission"],
        )),
        Step::CreateTable(LOGIN_ATTEMPTS),
        Step::CreateIndex(Index::new(
            "login_attempts_identifier",
            "login_attempts",
            &["action", "identifier", "attempted_at"],
        )),
        Step::CreateIndex(Index::new(
            "login_attempts_ip",
            "login_attempts",
            &["action", "ip", "attempted_at"],
        )),
        Step::CreateIndex(Index::new(
            "login_attempts_attempted_at",
            "login_attempts",
            &["action", "attempted_at"],
        )),
        Step::CreateTable(USER_TOKENS),
        Step::CreateIndex(Index::new(
            "user_tokens_expires_at",
            "user_tokens",
            &["expires_at"],
        )),
        SEED_ROLES,
    ],
);

#[cfg(test)]
mod tests {
    use corlith_db::Dialect;
    use corlith_db::schema::render;

    use super::*;

    #[test]
    fn renders_on_every_dialect() {
        for dialect in [Dialect::Postgres, Dialect::MySql, Dialect::Sqlite] {
            let statements = render(SCHEMA, dialect).expect("valid");
            let steps: usize = SCHEMA.iter().map(|migration| migration.steps.len()).sum();
            assert_eq!(statements.len(), steps, "{dialect:?}");
        }
    }
}
