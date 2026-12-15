//! `db harden`: the low-privilege runtime role (see `corlith_kernel::harden`).

use corlith_core::{Error, Result};
use corlith_db::Db;

use crate::user::read_password;
use crate::{DbCommand, Environment, Io};

pub async fn run(command: DbCommand, env: &Environment, io: &mut Io<'_>) -> Result<()> {
    match command {
        DbCommand::Harden { role, password } => {
            // The schema first, as its owner (the role is granted what exists).
            drop(env.setup().await?);
            let owner = match &env.db {
                Some(db) => db.clone(),
                None => {
                    let mut settings = env.settings.database.clone();
                    if let Some(owner) = &settings.owner_url {
                        settings.url.clone_from(owner);
                    }
                    Db::connect(&settings).await?
                }
            };
            if owner.backend() == corlith_db::Backend::Sqlite {
                return Err(Error::config(corlith_db::SQLITE_HAS_NO_ROLES));
            }
            let password = read_password(&password, env, io)?;
            let statements =
                corlith_kernel::harden::create_runtime_role(&owner, &role, &password).await?;
            for statement in statements {
                io.line(format!("  {statement}"))?;
            }
            io.line(format!(
                "Runtime role {role} is ready: it reads and writes the application's tables \
                 but cannot change or delete audit records or ledger entries, truncate, or \
                 change the schema."
            ))?;
            io.line(format!(
                "Run the application as it: set database.url to sign in as {role}, \
                 database.owner_url to the schema owner's connection (migrations run there) \
                 and database.runtime_role = \"{role}\"."
            ))
        }
    }
}
