//! DDL snapshots: every schema-DSL feature rendered for each dialect, and the validation
//! rules. No database needed.

use corlith_core::Error;
use corlith_db::Dialect;
use corlith_db::schema::{
    Check, Column, ColumnDefault, ForeignKey, Index, Migration, OnDelete, Sql, Step, Table, Type,
    Unique, render,
};

const ACCOUNTS: Table = Table::new("accounts")
    .columns(&[
        Column::new("id", Type::Uuid),
        Column::new("handle", Type::Text { max: Some(64) }),
        Column::new("bio", Type::Text { max: None }).nullable(),
        Column::new("active", Type::Bool).default(ColumnDefault::Bool(true)),
        Column::new("hidden", Type::Bool).default(ColumnDefault::Bool(false)),
        Column::new("logins", Type::Int).default(ColumnDefault::Int(0)),
        Column::new("quota", Type::BigInt).default(ColumnDefault::Int(-5)),
        Column::new("prefs", Type::Json).default(ColumnDefault::Json("{}")),
        Column::new("seen", Type::Timestamp).nullable(),
        Column::new("motto", Type::Text { max: None }).default(ColumnDefault::Text("it's \\ ok")),
        Column::new("tag", Type::Text { max: Some(8) }).default(ColumnDefault::Text("new")),
    ])
    .primary_key(&["id"])
    .uniques(&[Unique::new("accounts_handle_key", &["handle"])])
    .checks(&[Check::new("accounts_logins_check", "logins >= 0")]);

const MEMBERSHIPS: Table = Table::new("memberships")
    .columns(&[
        Column::new("account", Type::Uuid),
        Column::new("team", Type::Text { max: Some(64) }),
        Column::new("sponsor", Type::Uuid).nullable(),
        Column::new("mentor", Type::Uuid).nullable(),
        Column::new("buddy", Type::Uuid).nullable(),
    ])
    .primary_key(&["account", "team"])
    .foreign_keys(&[
        ForeignKey::new(
            "memberships_account_fkey",
            &["account"],
            "accounts",
            &["id"],
        )
        .on_delete(OnDelete::Cascade),
        ForeignKey::new(
            "memberships_sponsor_fkey",
            &["sponsor"],
            "accounts",
            &["id"],
        )
        .on_delete(OnDelete::SetNull),
        ForeignKey::new("memberships_mentor_fkey", &["mentor"], "accounts", &["id"])
            .on_delete(OnDelete::Restrict),
        ForeignKey::new("memberships_buddy_fkey", &["buddy"], "accounts", &["id"]),
    ]);

const ALL: Migration = Migration::new(
    "demo",
    "0001_all",
    &[
        Step::CreateTable(ACCOUNTS),
        Step::CreateTable(MEMBERSHIPS),
        Step::CreateIndex(Index::new(
            "memberships_team_idx",
            "memberships",
            &["team", "account"],
        )),
        Step::CreateIndex(Index::new("accounts_seen_key", "accounts", &["seen"]).unique()),
        Step::AddColumn {
            table: "accounts",
            column: Column::new("score", Type::Int).default(ColumnDefault::Int(1)),
        },
        Step::DropIndex {
            table: "accounts",
            name: "accounts_seen_key",
        },
        Step::DropTable("memberships"),
        Step::Raw {
            postgres: Sql::Run("CREATE INDEX accounts_prefs_gin ON accounts USING GIN (prefs)"),
            mysql: Sql::Skip,
            sqlite: Sql::Run("ANALYZE"),
        },
    ],
);

fn rendered(dialect: Dialect) -> Vec<String> {
    render(&[ALL], dialect).expect("valid schema")
}

#[test]
fn postgres_ddl() {
    let expected = [
        r#"CREATE TABLE "accounts" (
    "id" UUID NOT NULL,
    "handle" VARCHAR(64) COLLATE "C" NOT NULL,
    "bio" TEXT COLLATE "C",
    "active" BOOLEAN NOT NULL DEFAULT TRUE,
    "hidden" BOOLEAN NOT NULL DEFAULT FALSE,
    "logins" INTEGER NOT NULL DEFAULT 0,
    "quota" BIGINT NOT NULL DEFAULT -5,
    "prefs" JSONB NOT NULL DEFAULT '{}',
    "seen" TIMESTAMPTZ,
    "motto" TEXT COLLATE "C" NOT NULL DEFAULT 'it''s \ ok',
    "tag" VARCHAR(8) COLLATE "C" NOT NULL DEFAULT 'new',
    CONSTRAINT "accounts_pkey" PRIMARY KEY ("id"),
    CONSTRAINT "accounts_handle_key" UNIQUE ("handle"),
    CONSTRAINT "accounts_logins_check" CHECK (logins >= 0)
)"#,
        r#"CREATE TABLE "memberships" (
    "account" UUID NOT NULL,
    "team" VARCHAR(64) COLLATE "C" NOT NULL,
    "sponsor" UUID,
    "mentor" UUID,
    "buddy" UUID,
    CONSTRAINT "memberships_pkey" PRIMARY KEY ("account", "team"),
    CONSTRAINT "memberships_account_fkey" FOREIGN KEY ("account") REFERENCES "accounts" ("id") ON DELETE CASCADE,
    CONSTRAINT "memberships_sponsor_fkey" FOREIGN KEY ("sponsor") REFERENCES "accounts" ("id") ON DELETE SET NULL,
    CONSTRAINT "memberships_mentor_fkey" FOREIGN KEY ("mentor") REFERENCES "accounts" ("id") ON DELETE RESTRICT,
    CONSTRAINT "memberships_buddy_fkey" FOREIGN KEY ("buddy") REFERENCES "accounts" ("id")
)"#,
        r#"CREATE INDEX "memberships_team_idx" ON "memberships" ("team", "account")"#,
        r#"CREATE UNIQUE INDEX "accounts_seen_key" ON "accounts" ("seen")"#,
        r#"ALTER TABLE "accounts" ADD COLUMN "score" INTEGER NOT NULL DEFAULT 1"#,
        r#"DROP INDEX "accounts_seen_key""#,
        r#"DROP TABLE "memberships""#,
        "CREATE INDEX accounts_prefs_gin ON accounts USING GIN (prefs)",
    ];
    assert_eq!(rendered(Dialect::Postgres), expected);
}

#[test]
fn mysql_ddl() {
    let expected = [
        r#"CREATE TABLE `accounts` (
    `id` BINARY(16) NOT NULL,
    `handle` VARCHAR(64) COLLATE utf8mb4_0900_bin NOT NULL,
    `bio` LONGTEXT COLLATE utf8mb4_0900_bin,
    `active` BOOLEAN NOT NULL DEFAULT TRUE,
    `hidden` BOOLEAN NOT NULL DEFAULT FALSE,
    `logins` INT NOT NULL DEFAULT 0,
    `quota` BIGINT NOT NULL DEFAULT -5,
    `prefs` JSON NOT NULL DEFAULT ('{}'),
    `seen` DATETIME(6),
    `motto` LONGTEXT COLLATE utf8mb4_0900_bin NOT NULL DEFAULT ('it''s \\ ok'),
    `tag` VARCHAR(8) COLLATE utf8mb4_0900_bin NOT NULL DEFAULT 'new',
    PRIMARY KEY (`id`),
    UNIQUE KEY `accounts_handle_key` (`handle`),
    CONSTRAINT `accounts_logins_check` CHECK (logins >= 0)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_bin"#,
        r#"CREATE TABLE `memberships` (
    `account` BINARY(16) NOT NULL,
    `team` VARCHAR(64) COLLATE utf8mb4_0900_bin NOT NULL,
    `sponsor` BINARY(16),
    `mentor` BINARY(16),
    `buddy` BINARY(16),
    PRIMARY KEY (`account`, `team`),
    CONSTRAINT `memberships_account_fkey` FOREIGN KEY (`account`) REFERENCES `accounts` (`id`) ON DELETE CASCADE,
    CONSTRAINT `memberships_sponsor_fkey` FOREIGN KEY (`sponsor`) REFERENCES `accounts` (`id`) ON DELETE SET NULL,
    CONSTRAINT `memberships_mentor_fkey` FOREIGN KEY (`mentor`) REFERENCES `accounts` (`id`) ON DELETE RESTRICT,
    CONSTRAINT `memberships_buddy_fkey` FOREIGN KEY (`buddy`) REFERENCES `accounts` (`id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_bin"#,
        "CREATE INDEX `memberships_team_idx` ON `memberships` (`team`, `account`)",
        "CREATE UNIQUE INDEX `accounts_seen_key` ON `accounts` (`seen`)",
        "ALTER TABLE `accounts` ADD COLUMN `score` INT NOT NULL DEFAULT 1",
        "DROP INDEX `accounts_seen_key` ON `accounts`",
        "DROP TABLE `memberships`",
    ];
    assert_eq!(rendered(Dialect::MySql), expected);
    // MariaDB has no `utf8mb4_0900_bin` before 11.4: its NO PAD binary collation is named
    // differently; nothing else changes.
    let mariadb: Vec<String> = expected
        .iter()
        .map(|sql| sql.replace("utf8mb4_0900_bin", "utf8mb4_nopad_bin"))
        .collect();
    assert_eq!(
        corlith_db::schema::render_for(&[ALL], corlith_db::Backend::MariaDb).expect("valid"),
        mariadb
    );
}

#[test]
fn sqlite_ddl() {
    let expected = [
        r#"CREATE TABLE "accounts" (
    "id" BLOB NOT NULL CHECK (length("id") = 16),
    "handle" TEXT NOT NULL CHECK (length("handle") <= 64),
    "bio" TEXT,
    "active" BOOLEAN NOT NULL DEFAULT TRUE,
    "hidden" BOOLEAN NOT NULL DEFAULT FALSE,
    "logins" INTEGER NOT NULL DEFAULT 0,
    "quota" INTEGER NOT NULL DEFAULT -5,
    "prefs" TEXT NOT NULL DEFAULT '{}' CHECK (json_valid("prefs")),
    "seen" TEXT CHECK (length("seen") = 27),
    "motto" TEXT NOT NULL DEFAULT 'it''s \ ok',
    "tag" TEXT NOT NULL DEFAULT 'new' CHECK (length("tag") <= 8),
    CONSTRAINT "accounts_pkey" PRIMARY KEY ("id"),
    CONSTRAINT "accounts_handle_key" UNIQUE ("handle"),
    CONSTRAINT "accounts_logins_check" CHECK (logins >= 0)
)"#,
        r#"CREATE TABLE "memberships" (
    "account" BLOB NOT NULL CHECK (length("account") = 16),
    "team" TEXT NOT NULL CHECK (length("team") <= 64),
    "sponsor" BLOB CHECK (length("sponsor") = 16),
    "mentor" BLOB CHECK (length("mentor") = 16),
    "buddy" BLOB CHECK (length("buddy") = 16),
    CONSTRAINT "memberships_pkey" PRIMARY KEY ("account", "team"),
    CONSTRAINT "memberships_account_fkey" FOREIGN KEY ("account") REFERENCES "accounts" ("id") ON DELETE CASCADE,
    CONSTRAINT "memberships_sponsor_fkey" FOREIGN KEY ("sponsor") REFERENCES "accounts" ("id") ON DELETE SET NULL,
    CONSTRAINT "memberships_mentor_fkey" FOREIGN KEY ("mentor") REFERENCES "accounts" ("id") ON DELETE RESTRICT,
    CONSTRAINT "memberships_buddy_fkey" FOREIGN KEY ("buddy") REFERENCES "accounts" ("id")
)"#,
        r#"CREATE INDEX "memberships_team_idx" ON "memberships" ("team", "account")"#,
        r#"CREATE UNIQUE INDEX "accounts_seen_key" ON "accounts" ("seen")"#,
        r#"ALTER TABLE "accounts" ADD COLUMN "score" INTEGER NOT NULL DEFAULT 1"#,
        r#"DROP INDEX "accounts_seen_key""#,
        r#"DROP TABLE "memberships""#,
        "ANALYZE",
    ];
    assert_eq!(rendered(Dialect::Sqlite), expected);
}

/// Render a one-migration schema and return the configuration error.
fn rejected(steps: &'static [Step]) -> String {
    match render(&[Migration::new("demo", "0001", steps)], Dialect::Postgres) {
        Err(Error::Config(message)) => message,
        other => panic!("expected a configuration error, got {other:?}"),
    }
}

const ID: Column = Column::new("id", Type::Int);
const SIMPLE: Table = Table::new("simple").columns(&[ID]).primary_key(&["id"]);

#[test]
fn names_must_be_portable_and_unique() {
    assert_eq!(
        "a234567890123456789012345678901234567890123456789012345678901234".len(),
        64
    );
    const CASES: [(&[Step], &str); 7] = [
        (
            &[Step::CreateTable(Table::new("Bad").columns(&[ID]))],
            "`Bad` is not a valid name",
        ),
        (
            &[Step::CreateTable(Table::new("1x").columns(&[ID]))],
            "`1x` is not a valid name",
        ),
        (
            &[Step::CreateTable(Table::new("has space").columns(&[ID]))],
            "`has space` is not a valid name",
        ),
        (
            &[Step::CreateTable(
                Table::new("a234567890123456789012345678901234567890123456789012345678901234")
                    .columns(&[ID]),
            )],
            "is not a valid name",
        ),
        // `<table>_pkey` must fit too.
        (
            &[Step::CreateTable(
                Table::new("a2345678901234567890123456789012345678901234567890123456789")
                    .columns(&[ID])
                    .primary_key(&["id"]),
            )],
            "_pkey` is not a valid name",
        ),
        (
            &[Step::CreateTable(SIMPLE), Step::CreateTable(SIMPLE)],
            "table `simple` already exists",
        ),
        (
            &[
                Step::CreateTable(SIMPLE),
                Step::CreateIndex(Index::new("simple_pkey", "simple", &["id"])),
            ],
            "the name `simple_pkey` is already used",
        ),
    ];
    for (steps, message) in CASES {
        let error = rejected(steps);
        assert!(error.contains(message), "{message}: {error}");
        assert!(error.starts_with("migration demo/0001 step "), "{error}");
    }
}

#[test]
fn columns_and_keys_are_checked() {
    const CASES: [(&[Step], &str); 14] = [
        (
            &[Step::CreateTable(Table::new("t"))],
            "table `t` has no columns",
        ),
        (
            &[Step::CreateTable(Table::new("t").columns(&[ID, ID]))],
            "column `id` is declared twice",
        ),
        (
            &[Step::CreateTable(Table::new("t").columns(&[Column::new(
                "c",
                Type::Text { max: Some(0) },
            )]))],
            "zero length",
        ),
        (
            &[Step::CreateTable(
                Table::new("t").columns(&[Column::new("c", Type::Text { max: Some(2) })
                    .default(ColumnDefault::Text("toolong"))]),
            )],
            "default of `c` does not fit",
        ),
        (
            &[Step::CreateTable(Table::new("t").columns(&[
                Column::new("c", Type::Uuid).default(ColumnDefault::Int(1)),
            ]))],
            "default of `c` does not fit",
        ),
        (
            &[Step::CreateTable(
                Table::new("t").columns(&[ID]).primary_key(&["nope"]),
            )],
            "unknown column `nope`",
        ),
        (
            &[Step::CreateTable(
                Table::new("t")
                    .columns(&[ID])
                    .primary_key(&[])
                    .uniques(&[Unique::new("t_key", &[])]),
            )],
            "a key needs at least one column",
        ),
        (
            &[Step::CreateTable(
                Table::new("t").columns(&[ID]).primary_key(&["id", "id"]),
            )],
            "key column `id` is listed twice",
        ),
        (
            &[Step::CreateTable(
                Table::new("t")
                    .columns(&[Column::new("c", Type::Text { max: None })])
                    .primary_key(&["c"]),
            )],
            "column `c` cannot be in a key",
        ),
        (
            &[Step::CreateTable(
                Table::new("t")
                    .columns(&[Column::new("c", Type::Json)])
                    .primary_key(&["c"]),
            )],
            "column `c` cannot be in a key",
        ),
        (
            &[Step::CreateTable(
                Table::new("t")
                    .columns(&[Column::new("c", Type::Text { max: Some(769) })])
                    .primary_key(&["c"]),
            )],
            "is 3076 bytes; the limit is 3072",
        ),
        (
            &[Step::CreateTable(
                Table::new("t")
                    .columns(&[ID.nullable()])
                    .primary_key(&["id"]),
            )],
            "primary-key column `id` must be NOT NULL",
        ),
        (
            &[Step::CreateTable(
                Table::new("t")
                    .columns(&[ID])
                    .checks(&[Check::new("t_check", " ")]),
            )],
            "check `t_check` is empty",
        ),
        (
            &[
                Step::CreateTable(SIMPLE),
                Step::AddColumn {
                    table: "simple",
                    column: Column::new("c", Type::Int),
                },
            ],
            "is NOT NULL, so it needs a default",
        ),
    ];
    for (steps, message) in CASES {
        let error = rejected(steps);
        assert!(error.contains(message), "{message}: {error}");
    }
}

#[test]
fn references_and_drops_are_checked() {
    const CHILD_COLUMNS: &[Column] = &[
        Column::new("id", Type::Int),
        Column::new("parent", Type::Int),
        Column::new("label", Type::Text { max: Some(10) }).nullable(),
    ];
    let child = |fk: ForeignKey| {
        Step::CreateTable(
            Table::new("child")
                .columns(CHILD_COLUMNS)
                .foreign_keys(Box::leak(Box::new([fk]))),
        )
    };
    let fk = |columns: &'static [&'static str],
              table: &'static str,
              references: &'static [&'static str]| {
        ForeignKey::new("child_fkey", columns, table, references)
    };
    let cases: Vec<(Vec<Step>, &str)> = vec![
        (
            vec![child(fk(&["parent"], "missing", &["id"]))],
            "unknown table `missing`",
        ),
        (
            vec![
                Step::CreateTable(SIMPLE),
                child(fk(&["parent", "id"], "simple", &["id"])),
            ],
            "has 2 columns but references 1",
        ),
        (
            vec![
                Step::CreateTable(Table::new("plain").columns(&[ID])),
                child(fk(&["parent"], "plain", &["id"])),
            ],
            "must reference the primary key or a unique constraint",
        ),
        (
            vec![
                Step::CreateTable(SIMPLE),
                child(fk(&["label"], "simple", &["id"])),
            ],
            "`label` and `id` have different types",
        ),
        (
            vec![
                Step::CreateTable(SIMPLE),
                child(fk(&["parent"], "simple", &["id"]).on_delete(OnDelete::SetNull)),
            ],
            "sets `parent` to NULL, so it must be nullable",
        ),
        (
            vec![
                Step::CreateTable(SIMPLE),
                child(fk(&["parent"], "simple", &["id"])),
                Step::DropTable("simple"),
            ],
            "table `simple` is still referenced by `child`",
        ),
        (vec![Step::DropTable("simple")], "unknown table `simple`"),
        (
            vec![
                Step::CreateTable(SIMPLE),
                Step::DropIndex {
                    table: "simple",
                    name: "simple_pkey",
                },
            ],
            "`simple_pkey` is not an index on `simple`",
        ),
        (
            vec![
                Step::CreateTable(SIMPLE),
                Step::CreateIndex(Index::new("simple_idx", "simple", &["id"])),
                Step::DropIndex {
                    table: "other",
                    name: "simple_idx",
                },
            ],
            "`simple_idx` is not an index on `other`",
        ),
        (
            vec![Step::CreateIndex(Index::new("x_idx", "nowhere", &["id"]))],
            "unknown table `nowhere`",
        ),
        (
            vec![Step::AddColumn {
                table: "nowhere",
                column: ID,
            }],
            "unknown table `nowhere`",
        ),
        (
            vec![Step::Raw {
                postgres: Sql::Run(" "),
                mysql: Sql::Skip,
                sqlite: Sql::Skip,
            }],
            "raw SQL is empty",
        ),
    ];
    for (steps, message) in cases {
        let error = rejected(Box::leak(steps.into_boxed_slice()));
        assert!(error.contains(message), "{message}: {error}");
    }
}

#[test]
fn self_references_and_dropped_names_are_allowed() {
    const TREE: Table = Table::new("tree")
        .columns(&[
            Column::new("id", Type::Int),
            Column::new("parent", Type::Int).nullable(),
        ])
        .primary_key(&["id"])
        .foreign_keys(&[
            ForeignKey::new("tree_parent_fkey", &["parent"], "tree", &["id"])
                .on_delete(OnDelete::SetNull),
        ]);
    const STEPS: &[Step] = &[
        Step::CreateTable(TREE),
        Step::CreateIndex(Index::new("tree_parent_idx", "tree", &["parent"])),
        Step::DropIndex {
            table: "tree",
            name: "tree_parent_idx",
        },
        // A dropped name can be reused, and a dropped table can be recreated.
        Step::CreateIndex(Index::new("tree_parent_idx", "tree", &["parent", "id"])),
        Step::DropTable("tree"),
        Step::CreateTable(TREE),
    ];
    let sql = render(&[Migration::new("demo", "0001", STEPS)], Dialect::Postgres).expect("valid");
    assert_eq!(sql.len(), 6);
}

#[test]
fn migration_lists_are_checked() {
    const STEP: &[Step] = &[Step::CreateTable(SIMPLE)];
    let error = |list: &[Migration]| match render(list, Dialect::Sqlite) {
        Err(Error::Config(message)) => message,
        other => panic!("expected a configuration error, got {other:?}"),
    };
    assert!(error(&[Migration::new("demo", "0001", &[])]).contains("has no steps"));
    assert!(
        error(&[
            Migration::new("demo", "0001", STEP),
            Migration::new("demo", "0001", STEP)
        ])
        .contains("is listed twice")
    );
    assert!(error(&[Migration::new("", "0001", STEP)]).contains("not a valid provider"));
    assert!(error(&[Migration::new("demo", "bad name", STEP)]).contains("not a valid provider"));
    assert!(
        error(&[Migration::new(
            "demo",
            Box::leak("x".repeat(129).into_boxed_str()),
            STEP
        )])
        .contains("not a valid provider")
    );
    // Providers and names may use dots and dashes.
    assert!(
        render(
            &[Migration::new("my-module.v2", "0001_init", STEP)],
            Dialect::MySql
        )
        .is_ok()
    );
}
