//! The effects written by hand in `effects/` read as effect files.

use bevy_render_vfx::{EffectDescription, FORMAT};

fn read(file: &str) -> EffectDescription {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("effects")
        .join(file);
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|error| panic!("{file}: {error}"))
}

#[test]
fn the_liquids_effects_read() {
    for file in ["lava_embers.effect.json", "hot_spring_steam.effect.json"] {
        let effect = read(file);
        assert_eq!(effect.format, FORMAT, "{file}");
        assert!(!effect.emitters.is_empty(), "{file}");
        for emitter in &effect.emitters {
            assert!(emitter.drawn(), "{file}: {}", emitter.name);
            assert!(emitter.rate > 0.0 && emitter.lifetime[0] <= emitter.lifetime[1]);
            // A soft dot: there are no textures beside them to load.
            assert!(emitter.texture.is_none());
        }
    }
    // Embers glow (HDR, added) and rise.
    let embers = &read("lava_embers.effect.json").emitters[0];
    assert_eq!(embers.blend, "add");
    assert!(embers.velocity.min[1] > 0.0);
    assert!(embers.color_over_life.iter().any(|key| key[1] > 1.0));
}
