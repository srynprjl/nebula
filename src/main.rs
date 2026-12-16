mod app;
mod desktop;
mod icons;

fn main() -> cosmic::iced::Result {
    let settings = cosmic::app::Settings::default()
        .exit_on_close(false)
        .size(app::saved_window_size())
        .size_limits(
            cosmic::iced::Limits::NONE
                .min_width(860.0)
                .min_height(600.0),
        );

    cosmic::app::run::<app::AppModel>(settings, ())
}
