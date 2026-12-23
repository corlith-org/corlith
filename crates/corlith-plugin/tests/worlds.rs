//! Components of every interface version, made from the WIT files alone (their functions
//! only trap), so the version adapters are tested without a guest toolchain: which world a
//! component is taken for, that its imports link, and what it is refused.

use corlith_plugin::{InterfaceVersion, Runtime};

const CURRENT: &str = include_str!("../../../wit/plugin.wit");
const V0_2: &str = include_str!("../../../wit/frozen/plugin@0.2.0.wit");
const V0_1: &str = include_str!("../../../wit/frozen/plugin@0.1.0.wit");

#[path = "common/dummy.rs"]
mod dummy;
use dummy::component;

#[test]
fn every_supported_version_is_recognised_and_links() {
    let runtime = Runtime::shared().expect("runtime");
    for (wit, version) in [
        (CURRENT, InterfaceVersion::V0_3),
        (V0_2, InterfaceVersion::V0_2),
        (V0_1, InterfaceVersion::V0_1),
    ] {
        let wasm = component(wit);
        let compiled = runtime.compile(&wasm).expect("compiles");
        assert_eq!(compiled.interface(), version);
        let imports = runtime.component_imports(&wasm).expect("imports");
        let package = version.wit_package().replace('@', "/host@");
        assert!(imports.contains(&package), "{version}: {imports:?}");
    }
}

#[test]
fn a_component_is_held_to_the_version_it_names() {
    let runtime = Runtime::shared().expect("runtime");
    // An older version does not gain the imports of a newer one.
    let smuggled = V0_2.replace(
        "    kv-get: func(",
        "    mail-send: func(mail: string) -> result<string, plugin-error>;\n    kv-get: func(",
    );
    assert_ne!(smuggled, V0_2);
    // A version nobody knows, and the current one without an export it must have.
    let unknown = CURRENT.replace("corlith:plugin@0.3.0", "corlith:plugin@0.4.0");
    let jobless = CURRENT.replace("export handle-job:", "export handle-jobs:");
    assert_ne!(jobless, CURRENT);
    for (what, wit) in [
        ("smuggled import", smuggled),
        ("unknown version", unknown),
        ("missing export", jobless),
    ] {
        assert!(runtime.compile(&component(&wit)).is_err(), "{what}");
    }
}
