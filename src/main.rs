use actix_web::{web, App, HttpRequest, HttpResponse, HttpServer, Responder};
use enigo::*;
use std::{sync::Mutex, time::Duration};

use mime_guess::from_path;
use rust_embed::RustEmbed;

#[derive(RustEmbed)]
#[folder = "public/"]
struct Asset;

fn handle_embedded_file(path: &str) -> HttpResponse {
    match Asset::get(path) {
        Some(content) => {
            let mime = from_path(path).first_or_octet_stream();
            HttpResponse::Ok()
                .content_type(mime)
                .body(content.data.into_owned())
        }
        None => HttpResponse::NotFound().body("404 Not Found"),
    }
}

fn press(key: enigo::Key) {
    let settings = enigo::Settings::default();
    if let Ok(mut en) = Enigo::new(&settings) {
        // Use the key method with Direction::Click for a press and release
        let _ = en.key(key, enigo::Direction::Click);
    } else {
        eprintln!("Failed to initialize Enigo");
    }
}

// Only the mouse button requires pairing; the keyboard controls keep their behavior.
struct MouseControl {
    token: String,
    click: Mutex<fn() -> Result<(), String>>,
}

impl MouseControl {
    fn new(token: String, click: fn() -> Result<(), String>) -> Self {
        Self {
            token,
            click: Mutex::new(click),
        }
    }
}

fn make_mouse_token() -> std::io::Result<String> {
    use std::fmt::Write as _;
    let mut bytes = [0_u8; 16];
    getrandom::fill(&mut bytes).map_err(|error| std::io::Error::other(error.to_string()))?;
    let mut token = String::with_capacity(32);
    for byte in bytes {
        write!(&mut token, "{byte:02x}").expect("writing to String cannot fail");
    }
    Ok(token)
}

fn double_click_left() -> Result<(), String> {
    // On macOS Enigo tracks the click count per instance. Both clicks must use
    // the same instance, with no pointer movement between them.
    let mut enigo = Enigo::new(&Settings::default()).map_err(|error| error.to_string())?;
    enigo
        .button(Button::Left, Direction::Click)
        .map_err(|error| error.to_string())?;
    std::thread::sleep(Duration::from_millis(35));
    enigo
        .button(Button::Left, Direction::Click)
        .map_err(|error| error.to_string())
}

async fn double_click(req: HttpRequest, mouse: web::Data<MouseControl>) -> HttpResponse {
    // A custom header prevents cross-origin forms from triggering a click.
    // The server does not grant CORS access to this endpoint.
    if req
        .headers()
        .get("x-tv-robot-mouse-token")
        .map(|value| value.as_bytes())
        != Some(mouse.token.as_bytes())
    {
        return HttpResponse::Unauthorized().finish();
    }

    match web::block(move || {
        let click = mouse.click.lock().map_err(|error| error.to_string())?;
        click()
    })
    .await
    {
        Ok(Ok(())) => HttpResponse::NoContent().finish(),
        Ok(Err(error)) => {
            eprintln!("Mouse input failed: {error}");
            HttpResponse::InternalServerError().body("Could not send mouse input")
        }
        Err(error) => {
            eprintln!("Mouse input task failed: {error}");
            HttpResponse::InternalServerError().body("Could not send mouse input")
        }
    }
}

#[cfg(target_os = "macos")]
fn sleep_system() {
    use std::process::Command;
    let _ = Command::new("pmset")
        .arg("sleepnow")
        .spawn()
        .map_err(|e| eprintln!("Failed to execute pmset sleepnow: {}", e));
}

#[cfg(not(target_os = "macos"))]
fn sleep_system() {
    // Sleep is only supported on macOS.
    eprintln!("sleep_system is a no-op on this platform");
}

async fn index() -> HttpResponse {
    handle_embedded_file("index.html")
}

async fn press_space() -> impl Responder {
    press(Key::Space);
    "Ok"
}

async fn press_left() -> impl Responder {
    press(Key::LeftArrow);
    "Ok"
}

async fn press_right() -> impl Responder {
    press(Key::RightArrow);
    "Ok"
}

async fn volume_down() -> impl Responder {
    press(Key::VolumeDown);
    "Ok"
}

async fn volume_up() -> impl Responder {
    press(Key::VolumeUp);
    "Ok"
}

async fn sleep_display() -> impl Responder {
    sleep_system();
    "Ok"
}

async fn platform() -> impl Responder {
    HttpResponse::Ok()
        .content_type("application/json")
        .body(format!("{{\"os\":\"{}\"}}", std::env::consts::OS))
}

#[actix_rt::main]
async fn main() -> std::io::Result<()> {
    let bind_address = std::env::var("TV_ROBOT_BIND_ADDR")
        .unwrap_or_else(|_| "0.0.0.0:3000".to_owned())
        .parse::<std::net::SocketAddr>()
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidInput, error))?;
    let advertised_address = if bind_address.ip().is_unspecified() {
        let ip = local_ip_address::local_ip().map_err(|error| {
            std::io::Error::other(format!("Cannot find the LAN address: {error}. Set TV_ROBOT_BIND_ADDR to a local address and port."))
        })?;
        std::net::SocketAddr::new(ip, bind_address.port())
    } else {
        bind_address
    };
    let url = format!("http://{advertised_address}/");
    let mouse = web::Data::new(MouseControl::new(make_mouse_token()?, double_click_left));
    let paired_url = format!("{url}#mouse={}", mouse.token);
    qr2term::print_qr(&paired_url).unwrap();
    println!("Server is running at: {url}");
    println!("Scan the QR code to pair the mouse button.");

    HttpServer::new(move || {
        App::new()
            .app_data(mouse.clone())
            .route("/", web::get().to(index))
            .route("/api/platform", web::get().to(platform))
            .route("/api/space", web::post().to(press_space))
            .route("/api/left", web::post().to(press_left))
            .route("/api/right", web::post().to(press_right))
            .route("/api/volume_down", web::post().to(volume_down))
            .route("/api/volume_up", web::post().to(volume_up))
            .route("/api/double_click", web::post().to(double_click))
            .route("/api/sleep", web::post().to(sleep_display))
    })
    .bind(bind_address)?
    .run()
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use actix_web::{http::StatusCode, test};
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[actix_rt::test]
    async fn double_click_requires_pairing_and_calls_input_once() {
        static CLICKS: AtomicUsize = AtomicUsize::new(0);
        let app = test::init_service(
            App::new()
                .app_data(web::Data::new(MouseControl::new(
                    "test-token".into(),
                    || {
                        CLICKS.fetch_add(1, Ordering::Relaxed);
                        Ok(())
                    },
                )))
                .route("/api/double_click", web::post().to(double_click)),
        )
        .await;

        for token in [None, Some("wrong-token"), Some("test-token")] {
            let mut request = test::TestRequest::post().uri("/api/double_click");
            if let Some(token) = token {
                request = request.insert_header(("x-tv-robot-mouse-token", token));
            }
            let response = test::call_service(&app, request.to_request()).await;
            let expected = if token == Some("test-token") {
                StatusCode::NO_CONTENT
            } else {
                StatusCode::UNAUTHORIZED
            };
            assert_eq!(response.status(), expected);
            assert_eq!(
                CLICKS.load(Ordering::Relaxed),
                usize::from(expected == StatusCode::NO_CONTENT)
            );
        }
    }
}
