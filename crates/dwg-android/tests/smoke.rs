//! Opens a drawing and draws it through the exported API (on the host).
//! `DWG_ANDROID_SAMPLE=path cargo test -p dwg-android`; skipped without it.

use dwg_android::Drawing;

#[test]
fn open_and_render() {
    let Ok(path) = std::env::var("DWG_ANDROID_SAMPLE") else {
        return;
    };
    let d = Drawing::open(path).unwrap();
    assert!(!d.layouts().is_empty());
    let w = d.initial_window(0).unwrap();
    let f = d.render(0, w, 800, false).unwrap();
    assert_eq!(f.width, 800);
    assert_eq!(f.rgba.len(), (f.width * f.height * 4) as usize);
    // Something besides the white background was drawn.
    assert!(f.rgba.chunks_exact(4).any(|p| p[..3] != [255, 255, 255]));
    // The GPU buffers build without a GL context.
    let t = std::time::Instant::now();
    d.gpu_scene(0, false, 0.0, 90.0).unwrap();
    eprintln!("gpu scene: {:?}", t.elapsed());
}
