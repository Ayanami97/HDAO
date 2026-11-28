//! Exercise the real preview worker, grid, animations and navigation in an isolated profile.
#[path = "support/heap.rs"]
mod heap;

use daozai::app::{App, Env, Options, SHELF_PAGE, WIN_H, WIN_W};
use eframe::egui::{self, pos2, vec2, Pos2, Rect};
use std::{collections::HashSet, fs};

#[test]
fn changing_shelf_columns_and_scrolling_reuses_textures_and_heap() {
    let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let root = std::env::temp_dir().join(format!("daozai-shelf-memory-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&root).unwrap();
    std::env::set_var("DAOZAI_DATA_DIR", &root);
    let source = root.join("source.png");
    image::RgbaImage::from_pixel(96, 96, image::Rgba([90, 170, 250, 255])).save(&source).unwrap();
    let files: Vec<_> = (0..144).map(|i| {
        let path = root.join(format!("f{i:03}.png"));
        fs::copy(&source, &path).unwrap();
        path
    }).collect();

    let ctx = egui::Context::default();
    let mut app = App::new(&ctx, Options { fetch_lyrics: false, pet_idle: 1e9 });
    app.settings.pet = false;
    // A failed batch must leave no in-memory references which would block the retry.
    fs::create_dir(root.join("shelf.txt")).unwrap();
    app.on_drop(files.clone());
    fs::remove_dir(root.join("shelf.txt")).unwrap();
    app.on_drop(files.clone());
    assert_eq!(daozai::model::Shelf::load().items, files);

    let mut env = Env { clock: "12:00:00".into(), today: "2026-11-01".into(), ..Default::default() };
    let mut seen = HashSet::new();
    let mut peak_previews = 0;
    let mut baseline = 0;
    let win = Rect::from_min_size(Pos2::ZERO, vec2(WIN_W, WIN_H));
    for cycle in 0..40 {
        app.settings.shelf_columns = 2 + cycle % 5;
        app.show_page(SHELF_PAGE);
        let mut draw = |cursor: Option<Pos2>, wheel: f32, elapsed: f64| {
            env.t += elapsed;
            env.cursor = cursor;
            let mut events = vec![cursor.map_or(egui::Event::PointerGone, egui::Event::PointerMoved)];
            if wheel != 0.0 {
                events.push(egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, wheel), modifiers: Default::default() });
            }
            let raw = egui::RawInput { time: Some(env.t), screen_rect: Some(win), events, ..Default::default() };
            let output = ctx.run(raw, |ctx| {
                egui::CentralPanel::default().frame(egui::Frame::new()).show(ctx, |ui| { app.frame(ui, win, &env); });
            });
            for shape in &output.shapes {
                if let egui::Shape::Text(text) = &shape.shape {
                    let name = text.galley.text();
                    if name.starts_with('f') && name.ends_with(".png") && shape.clip_rect.contains(text.visual_bounding_rect().center()) {
                        seen.insert(name.to_owned());
                    }
                }
            }
            let previews = ctx.tex_manager().read().allocated().filter(|(_, meta)| meta.name.starts_with("shelf:")).count();
            peak_previews = peak_previews.max(previews);
        };
        let cursor = Some(pos2(WIN_W / 2.0, 83.0));
        for _ in 0..65 { draw(cursor, 0.0, 1.0 / 120.0); }
        for _ in 0..14 {
            draw(cursor, if cycle % 2 == 0 { 40.0 } else { -40.0 }, 1.0 / 120.0);
            for _ in 0..8 { draw(cursor, 0.0, 1.0 / 120.0); }
        }
        draw(None, 0.0, 5.0);
        for _ in 0..85 { draw(None, 0.0, 1.0 / 120.0); }
        assert!(app.progress() < 0.05, "shelf did not collapse after leaving");
        if cycle == 19 { baseline = heap::live_bytes(); }
    }
    let growth = heap::live_bytes().saturating_sub(baseline);
    println!("40 shelf open/scroll/close cycles, {} distinct visible files, peak {peak_previews} preview textures, retained heap growth after warm-up: {growth} bytes", seen.len());
    assert!(seen.len() > 32);
    assert!(peak_previews <= 32);
    #[cfg(windows)]
    assert!(peak_previews > 0, "Windows shell previews did not load");
    assert!(growth < 2 * 1024 * 1024, "shelf retained {growth} extra bytes");
    drop(app);
    assert!(ctx.tex_manager().read().allocated().all(|(_, meta)| !meta.name.starts_with("shelf:")));
    fs::remove_dir_all(root).unwrap();
}
