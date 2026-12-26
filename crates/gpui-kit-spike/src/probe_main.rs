use flash_shot_gpui_kit_spike::configure_probe;

/// Starts the isolated gpui-kit compatibility window without touching the production app.
fn main() {
    gpui_kit::application().run(|cx| {
        gpui_kit::init(cx);
        configure_probe(cx);
    });
}
