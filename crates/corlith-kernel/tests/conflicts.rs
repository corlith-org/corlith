//! Two modules claiming the same route, menu item or permission: the build fails with an
//! error naming both modules and what they both claim (never a panic).

use corlith_core::Permission;
use corlith_db::Db;
use corlith_kernel::{AppBuilder, MenuItem, Module, Registrar, Routes};

#[derive(Clone, Copy)]
struct Claims {
    name: &'static str,
    route: Option<&'static str>,
    menu: Option<&'static str>,
    permission: Option<&'static str>,
}

impl Module for Claims {
    fn name(&self) -> &'static str {
        self.name
    }
    fn version(&self) -> &'static str {
        "1.0.0"
    }
    fn dependencies(&self) -> &'static [&'static str] {
        &["system"]
    }
    fn permissions(&self) -> Vec<Permission> {
        self.permission
            .map(|id| Permission::new(self.name, id, "Claimed"))
            .into_iter()
            .collect()
    }
    fn register(&self, registrar: &mut Registrar) {
        if let Some(id) = self.menu {
            registrar.menu_item(MenuItem::new(id, "Claimed", "/claimed"));
        }
    }
    fn routes(&self) -> Routes {
        async fn ok() -> &'static str {
            "ok"
        }
        match self.route {
            Some(path) => Routes::new().get(path, ok),
            None => Routes::new(),
        }
    }
}

const NONE: Claims = Claims {
    name: "",
    route: None,
    menu: None,
    permission: None,
};

async fn build_error(db: Db, first: Claims, second: Claims) -> String {
    AppBuilder::testing(db)
        .module(first)
        .module(second)
        .build()
        .await
        .expect_err("conflict")
        .to_string()
}

#[corlith_db::test]
async fn duplicate_routes_are_a_build_error(db: Db) {
    let error = build_error(
        db,
        Claims {
            name: "blog",
            route: Some("/news"),
            ..NONE
        },
        Claims {
            name: "shop",
            route: Some("/news"),
            ..NONE
        },
    )
    .await;
    assert!(
        error.contains("module `shop`")
            && error.contains("module `blog`")
            && error.contains("GET /news"),
        "{error}"
    );
}

#[corlith_db::test]
async fn duplicate_menu_items_are_a_build_error(db: Db) {
    let error = build_error(
        db,
        Claims {
            name: "blog",
            menu: Some("extras"),
            ..NONE
        },
        Claims {
            name: "shop",
            menu: Some("extras"),
            ..NONE
        },
    )
    .await;
    assert!(
        error.contains("menu item `extras` is declared by both module `blog` and module `shop`"),
        "{error}"
    );
}

#[corlith_db::test]
async fn duplicate_permissions_are_a_build_error(db: Db) {
    let error = build_error(
        db.clone(),
        Claims {
            name: "blog",
            permission: Some("extras.use"),
            ..NONE
        },
        Claims {
            name: "shop",
            permission: Some("extras.use"),
            ..NONE
        },
    )
    .await;
    assert!(
        error.contains(
            "permission `extras.use` is declared by both module `blog` and module `shop`"
        ),
        "{error}"
    );
    // A built-in module's permission counts too.
    let error = build_error(
        db,
        Claims {
            name: "blog",
            permission: Some("admin.access"),
            ..NONE
        },
        Claims {
            name: "shop",
            ..NONE
        },
    )
    .await;
    assert!(
        error.contains("module `auth`") && error.contains("module `blog`"),
        "{error}"
    );
}
