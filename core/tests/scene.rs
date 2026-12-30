use std::path::Path;

use govee_core::scene::{find_scene, load_scenes};

#[test]
fn find_scene_by_name_or_code() {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/data/scenes.yaml");
    let all = load_scenes(&file).unwrap();
    let candy = find_scene(&all, "candy cane").unwrap();
    assert_eq!(candy.name, "Candy Cane");
    let code = candy.code.to_string();
    assert_eq!(find_scene(&all, &code).unwrap().code, candy.code);
    let e = find_scene(&all, "No Such").unwrap_err();
    assert!(e.to_string().contains("\"No Such\""), "{e}");
}
