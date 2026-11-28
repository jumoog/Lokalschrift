//! Summaries from a language model server on this computer, such as LiteLLM or LightLLM, through the
//! OpenAI-style chat API they share.
//!
//! Only addresses on this computer are accepted, as the point is that the transcript stays here. What
//! the server does next is up to it: a LiteLLM proxy can pass requests on to a cloud provider.

use crate::summary::{self, Generated};
use anyhow::{Context, Result, anyhow, bail};
use std::net::IpAddr;
use std::time::Duration;

/// Models served this way differ a lot, and the API doesn't say how much each can read. This suits a
/// model with an 8,000-token context, and longer meetings are read in sections.
const MAX_PROMPT_TOKENS: usize = 6_000;
/// A reply gets more room than the limits for the built-in model, as some models reason first.
const MAX_RESPONSE_TOKENS: usize = 2_000;
/// Long enough for a large model on a CPU to answer one section.
const TIME_LIMIT: Duration = Duration::from_secs(20 * 60);

#[derive(Clone, Debug, PartialEq, Default)]
pub struct ServerSettings {
    pub url: String,
    pub model: String,
    /// Only for a server set up to ask for one.
    pub key: String,
}

/// Whether this names a host on this computer. Looks at the host itself, so that neither
/// `localhost.example.com` nor `localhost@example.com` counts.
fn is_on_this_computer(host: &str) -> bool {
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    host.eq_ignore_ascii_case("localhost")
        || bare.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// The chat endpoint for what the user typed, with or without `/v1` or the whole path.
fn chat_endpoint(url: &str) -> Result<String> {
    let url = url.trim().trim_end_matches('/');
    let rest = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"))
        .context("Die Adresse des Servers muss mit http:// oder https:// beginnen.")?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = match authority.rsplit_once(':') {
        // A colon inside brackets is part of an IPv6 address, not a port.
        Some((host, port)) if !port.contains(']') => host,
        _ => authority,
    };
    if authority.contains('@') || !is_on_this_computer(host) {
        bail!(
            "Der Server muss auf diesem Computer laufen, etwa http://localhost:4000, damit das Transkript hier bleibt."
        );
    }
    let base = url.strip_suffix("/chat/completions").unwrap_or(url);
    let base = base.strip_suffix("/v1").unwrap_or(base);
    Ok(format!("{base}/v1/chat/completions"))
}

/// The answer in a reply, and whether it was cut off by the length limit.
fn parse_reply(status: u16, body: &str) -> Result<(String, bool)> {
    let reply: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
    if !(200..300).contains(&status) {
        let error = &reply["error"];
        let message = error["message"]
            .as_str()
            .or_else(|| error.as_str())
            .or_else(|| reply["detail"].as_str())
            .unwrap_or("keine Einzelheiten angegeben");
        bail!(
            "Der Server hat mit einem Fehler geantwortet ({status}): {}",
            summary::brief_error(message)
        );
    }
    let choice = &reply["choices"][0];
    let text = choice["message"]["content"]
        .as_str()
        .context("Die Antwort des Servers enthielt keinen Text")?;
    Ok((
        text.to_string(),
        choice["finish_reason"].as_str() == Some("length"),
    ))
}

fn ask(endpoint: &str, settings: &ServerSettings, prompt: &str) -> Result<(String, bool)> {
    // Directly to the server: a redirect or a proxy could take the transcript somewhere else.
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .max_redirects(0)
        .proxy(None)
        .timeout_global(Some(TIME_LIMIT))
        .http_status_as_error(false)
        .build()
        .into();
    let request = serde_json::json!({
        "model": settings.model.trim(),
        "messages": [{"role": "user", "content": prompt}],
        "max_tokens": MAX_RESPONSE_TOKENS,
        "stream": false,
    });
    let mut call = agent
        .post(endpoint)
        .header("Content-Type", "application/json");
    let key = settings.key.trim();
    if !key.is_empty() {
        call = call.header("Authorization", &format!("Bearer {key}"));
    }
    // The cause goes in the message itself, as only the message is shown.
    let mut response = call.send(request.to_string().as_str()).map_err(|error| {
        anyhow!("Der Server unter {endpoint} ist nicht erreichbar: {error}. Läuft er?")
    })?;
    let status = response.status().as_u16();
    let body = response
        .body_mut()
        .read_to_string()
        .context("Die Antwort des Servers konnte nicht gelesen werden")?;
    parse_reply(status, &body)
}

/// Summarize a transcript with the model on the server.
pub fn summarize(
    lines: &[String],
    settings: &ServerSettings,
    on_progress: &mut dyn FnMut(&str),
) -> Result<String> {
    if settings.model.trim().is_empty() {
        bail!(
            "Wähle in den Einstellungen unter „Zusammenfassungen“, welches Modell der Server nutzen soll."
        );
    }
    let endpoint = chat_endpoint(&settings.url)?;
    let mut generate = |prompt: &str, limit: usize| {
        let (text, cut_off) = ask(&endpoint, settings, prompt)?;
        if cut_off && summary::clean_answer(&text).is_empty() {
            bail!(
                "Das Modell hat seinen ganzen Platz verbraucht, bevor es geantwortet hat, vielleicht durch langes Nachdenken. Versuche ein anderes Modell."
            );
        }
        Ok(Generated {
            text,
            // Reported as the whole allowance, which is how the summary knows to drop the last line.
            tokens: if cut_off { limit } else { 0 },
        })
    };
    summary::summarize_lines(
        lines,
        &mut generate,
        &summary::estimate_tokens,
        on_progress,
        MAX_PROMPT_TOKENS,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::mpsc;

    #[test]
    fn only_this_computer_is_accepted() {
        for good in [
            "http://localhost:4000",
            "http://LOCALHOST:4000/",
            "http://localhost:4000/v1",
            "http://127.0.0.1:8000/v1/",
            "https://localhost",
            "http://[::1]:8017",
            "http://[::1]",
            "http://localhost:4000/v1/chat/completions",
            "http://localhost:4000/chat/completions/",
        ] {
            let endpoint = chat_endpoint(good).unwrap();
            assert!(endpoint.ends_with("/v1/chat/completions"), "{endpoint}");
            assert_eq!(endpoint.matches("/v1").count(), 1, "{endpoint}");
            assert_eq!(
                endpoint.matches("/chat/completions").count(),
                1,
                "{endpoint}"
            );
        }
        for bad in [
            "http://example.com",
            "https://api.openai.com/v1",
            "http://192.168.1.20:4000",
            "http://localhost.example.com",
            "http://localhost@example.com",
            "http://example.com:80@localhost:4000",
            "http://example.com/localhost",
            "http://127.0.0.1.example.com",
            "localhost:4000",
            "ftp://localhost",
            "",
        ] {
            assert!(chat_endpoint(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn answers_and_errors_are_read() {
        let good = r#"{"choices":[{"message":{"content":"Grüße"},"finish_reason":"stop"}]}"#;
        assert_eq!(
            parse_reply(200, good).unwrap(),
            ("Grüße".to_string(), false)
        );
        let long = r#"{"choices":[{"message":{"content":"x"},"finish_reason":"length"}]}"#;
        assert!(parse_reply(200, long).unwrap().1);
        assert!(parse_reply(200, r#"{"choices":[]}"#).is_err());
        assert!(parse_reply(200, "no json").is_err());

        let openai = r#"{"error":{"message":"model not found"}}"#;
        let error = parse_reply(404, openai).unwrap_err().to_string();
        assert!(
            error.contains("model not found") && error.contains("404"),
            "{error}"
        );
        let flat = parse_reply(500, r#"{"error":"kaputt"}"#)
            .unwrap_err()
            .to_string();
        assert!(flat.contains("kaputt"), "{flat}");
        assert!(parse_reply(502, "<html>").is_err());
    }

    /// Answers each request in turn, and hands over what it received.
    fn stand_in_server(answers: Vec<String>) -> (String, mpsc::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let (sender, requests) = mpsc::channel();
        std::thread::spawn(move || {
            for answer in answers {
                let (mut socket, _) = listener.accept().unwrap();
                let mut received = Vec::new();
                let mut chunk = [0u8; 65536];
                loop {
                    let count = socket.read(&mut chunk).unwrap_or(0);
                    if count == 0 {
                        break;
                    }
                    received.extend_from_slice(&chunk[..count]);
                    let text = String::from_utf8_lossy(&received);
                    if let Some((head, body)) = text.split_once("\r\n\r\n") {
                        let length: usize = head
                            .lines()
                            .find_map(|l| {
                                let lower = l.to_lowercase();
                                lower
                                    .strip_prefix("content-length:")
                                    .map(|n| n.trim().parse().unwrap())
                            })
                            .unwrap_or(0);
                        if body.len() >= length {
                            break;
                        }
                    }
                }
                sender
                    .send(String::from_utf8_lossy(&received).into_owned())
                    .unwrap();
                socket.write_all(answer.as_bytes()).unwrap();
            }
        });
        (address, requests)
    }

    fn ok(text: &str) -> String {
        let body = serde_json::json!({
            "choices": [{"message": {"content": text}, "finish_reason": "stop"}]
        })
        .to_string();
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    fn settings(url: &str, key: &str) -> ServerSettings {
        ServerSettings {
            url: url.to_string(),
            model: "mein-modell".to_string(),
            key: key.to_string(),
        }
    }

    #[test]
    fn a_summary_comes_from_the_server() {
        let (url, requests) = stand_in_server(vec![
            ok(
                "THEMA: Angebot\nBESCHLUSS: Das Angebot liegt bei 78.800 Euro\nAUFGABE: Mira: Unterlagen, bis Freitag",
            ),
            ok("Es ging um das Angebot."),
        ]);
        let lines = ["Speaker 1: Das Angebot geht mit 78.800 Euro raus.".to_string()];
        let text = summarize(&lines, &settings(&url, "geheim"), &mut |_| {}).unwrap();
        assert!(text.contains("Es ging um das Angebot."), "{text}");
        assert!(text.contains("78.800 Euro"), "{text}");
        assert!(text.contains("Mira: Unterlagen"), "{text}");

        let first = requests.recv().unwrap();
        assert!(first.starts_with("POST /v1/chat/completions "), "{first}");
        let lower = first.to_lowercase();
        assert!(lower.contains("authorization: bearer geheim"), "{first}");
        assert!(
            first.contains("mein-modell") && first.contains("78.800"),
            "{first}"
        );
    }

    #[test]
    fn no_key_sends_no_authorization() {
        let (url, requests) = stand_in_server(vec![ok("THEMA: A"), ok("B")]);
        let lines = ["Speaker 1: Hallo".to_string()];
        summarize(&lines, &settings(&url, " "), &mut |_| {}).unwrap();
        assert!(
            !requests
                .recv()
                .unwrap()
                .to_lowercase()
                .contains("authorization")
        );
    }

    #[test]
    fn a_long_error_is_cut_short() {
        let quoted = format!(
            r#"{{"error":{{"message":"too long: {}"}}}}"#,
            "Geheim ".repeat(500)
        );
        let error = parse_reply(400, &quoted).unwrap_err().to_string();
        assert!(error.len() < 300, "{}", error.len());
    }

    #[test]
    fn running_out_of_room_while_reasoning_is_said_plainly() {
        let body = serde_json::json!({
            "choices": [{"message": {"content": "<think>Hm, also"}, "finish_reason": "length"}]
        })
        .to_string();
        let cut_off = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let (url, _requests) = stand_in_server(vec![cut_off]);
        let lines = ["Speaker 1: Hallo".to_string()];
        let error = summarize(&lines, &settings(&url, ""), &mut |_| {})
            .unwrap_err()
            .to_string();
        assert!(error.contains("ganzen Platz"), "{error}");
    }

    #[test]
    fn a_redirect_is_not_followed() {
        let moved = "HTTP/1.1 307 Temporary Redirect\r\nLocation: http://example.com/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
        let (url, _requests) = stand_in_server(vec![moved.to_string()]);
        let lines = ["Speaker 1: Hallo".to_string()];
        let error = summarize(&lines, &settings(&url, ""), &mut |_| {})
            .unwrap_err()
            .to_string();
        assert!(error.contains("307"), "{error}");
    }

    #[test]
    fn nothing_is_sent_to_another_computer_or_without_a_model() {
        let lines = ["Speaker 1: Hallo".to_string()];
        let away = settings("http://192.0.2.1:4000", "");
        let error = summarize(&lines, &away, &mut |_| {})
            .unwrap_err()
            .to_string();
        assert!(error.contains("auf diesem Computer"), "{error}");
        let no_model = ServerSettings {
            url: "http://localhost:4000".to_string(),
            ..ServerSettings::default()
        };
        assert!(summarize(&lines, &no_model, &mut |_| {}).is_err());
    }

    #[test]
    fn a_server_that_isnt_running_is_reported() {
        let unused = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        let lines = ["Speaker 1: Hallo".to_string()];
        let error = summarize(
            &lines,
            &settings(&format!("http://{unused}"), ""),
            &mut |_| {},
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("Läuft er"), "{error}");
    }
}
