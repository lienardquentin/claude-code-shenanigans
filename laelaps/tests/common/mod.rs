//! A local HTTP server standing in for public sites.

use std::thread;

use tiny_http::{Header, Response, Server};

/// Serves fixed pages on 127.0.0.1 and answers its port.
/// `/hello` is a page, `/to-hello` redirects to it, `/to-localhost` redirects to the same page under another host
/// name, `/big` is 2048 bytes and `/missing` is a 404.
#[allow(dead_code)]
pub fn site() -> u16 {
    let server = Server::http("127.0.0.1:0").expect("bind a local port");
    let port = server.server_addr().to_ip().expect("an IP address").port();
    thread::spawn(move || {
        for req in server.incoming_requests() {
            let location = |to: String| Header::from_bytes("Location", to).expect("ASCII header");
            let answer = match req.url() {
                "/hello" => Response::from_string("hello world"),
                "/to-hello" => Response::from_string("").with_status_code(302).with_header(location("/hello".into())),
                "/to-localhost" => Response::from_string("")
                    .with_status_code(302)
                    .with_header(location(format!("http://localhost:{port}/hello"))),
                "/big" => Response::from_string("x".repeat(2048)),
                _ => Response::from_string("not here").with_status_code(404),
            };
            req.respond(answer).expect("answer the request");
        }
    });
    port
}

/// SHA-256 of `hello world`.
#[allow(dead_code)]
pub const HELLO_SHA256: &str = "b94d27b9934d3e08a52e52d7da7dabfac484efe37a5380ee9088f7ace2efcde9";
