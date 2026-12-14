mod model;
mod ui;

use adw::prelude::*;
use gtk::{gio, glib};

use ui::window::Window;

pub const APP_ID: &str = "io.github.rhgrieve.Csview";

fn main() -> glib::ExitCode {
    gio::resources_register_include!("csview.gresource").expect("Failed to register resources");
    glib::set_application_name("CSView");

    let app = adw::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::HANDLES_OPEN)
        .build();

    app.connect_activate(|app| Window::new(app).present());
    app.connect_open(|app, files, _| {
        for file in files {
            let w = Window::new(app);
            w.present();
            w.open_file(file);
        }
    });
    app.connect_startup(|app| {
        let new_window = gio::SimpleAction::new("new-window", None);
        new_window.connect_activate(glib::clone!(
            #[weak]
            app,
            move |_, _| Window::new(&app).present()
        ));
        let quit = gio::SimpleAction::new("quit", None);
        quit.connect_activate(glib::clone!(
            #[weak]
            app,
            move |_, _| {
                // Closing each window runs its unsaved-changes guard.
                for w in app.windows() {
                    w.close();
                }
            }
        ));
        // "Wrap Text" is app-wide and remembered; every window follows its state.
        let wrap =
            gio::SimpleAction::new_stateful("wrap", None, &ui::settings::wrap().to_variant());
        wrap.connect_change_state(|a, v| {
            if let Some(on) = v.and_then(|v| v.get::<bool>()) {
                a.set_state(&on.to_variant());
                ui::settings::set_wrap(on);
            }
        });
        app.add_action(&new_window);
        app.add_action(&quit);
        app.add_action(&wrap);

        for (action, accels) in [
            ("app.new-window", &["<Control>n"][..]),
            ("app.quit", &["<Control>q"]),
            ("window.close", &["<Control>w"]),
            ("win.open", &["<Control>o"]),
            ("win.save", &["<Control>s"]),
            ("win.save-as", &["<Control><Shift>s"]),
            ("win.find", &["<Control>f"]),
            ("win.toggle-stats", &["F9"]),
            ("app.wrap", &["<Alt>z"]),
            ("win.shortcuts", &["<Control>question"]),
        ] {
            app.set_accels_for_action(action, accels);
        }
    });

    app.run()
}
