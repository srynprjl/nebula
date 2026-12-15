mod app;
mod desktop;

fn main() -> cosmic::iced::Result {
    let settings = cosmic::app::Settings::default()
        .size(app::window_size())
        .size_limits(
            cosmic::iced::Limits::NONE
                .min_width(860.0)
                .min_height(600.0),
        );

    cosmic::app::run::<app::AppModel>(settings, ())
}
