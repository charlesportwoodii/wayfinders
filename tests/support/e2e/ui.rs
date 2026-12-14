use std::net::SocketAddr;

use reqwest::header::{CONTENT_TYPE, COOKIE, SET_COOKIE};
use rustls::pki_types::CertificateDer;

use super::{PASS, USER};

pub struct Ui {
    pub http: reqwest::Client,
    port: u16,
    cookie: String,
    csrf: String,
}

pub fn enc(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

pub fn hidden(html: &str, name: &str) -> String {
    let marker = format!("name=\"{name}\" value=\"");
    let start = html
        .find(&marker)
        .unwrap_or_else(|| panic!("no {name} field in page"))
        + marker.len();
    let end = html[start..].find('"').unwrap();
    html[start..start + end].to_string()
}

fn cookie_pair(resp: &reqwest::Response, name: &str) -> String {
    resp.headers()
        .get_all(SET_COOKIE)
        .iter()
        .map(|v| v.to_str().unwrap())
        .find(|c| c.starts_with(&format!("{name}=")))
        .map(|c| c.split(';').next().unwrap().to_string())
        .unwrap_or_else(|| panic!("no {name} cookie"))
}

impl Ui {
    pub async fn login(addr: SocketAddr, der: &CertificateDer<'static>) -> Ui {
        let http = reqwest::Client::builder()
            .tls_certs_only([reqwest::Certificate::from_der(der).unwrap()])
            .resolve("localhost", addr)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();
        let mut ui = Ui {
            http,
            port: addr.port(),
            cookie: String::new(),
            csrf: String::new(),
        };
        let page = ui.http.get(ui.url("/login")).send().await.unwrap();
        let pre = cookie_pair(&page, "wf_login");
        let token = hidden(&page.text().await.unwrap(), "csrf");
        let resp = ui
            .http
            .post(ui.url("/login"))
            .header(COOKIE, pre)
            .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(format!(
                "username={}&password={}&csrf={token}",
                enc(USER),
                enc(PASS)
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 303, "login");
        ui.cookie = cookie_pair(&resp, "wf_session");
        let home = ui.get("/").await.text().await.unwrap();
        ui.csrf = hidden(&home, "csrf");
        ui
    }

    pub fn url(&self, path: &str) -> String {
        format!("https://localhost:{}{path}", self.port)
    }

    pub async fn get(&self, path: &str) -> reqwest::Response {
        self.http
            .get(self.url(path))
            .header(COOKIE, &self.cookie)
            .send()
            .await
            .unwrap()
    }

    pub async fn page(&self, path: &str) -> String {
        let r = self.get(path).await;
        assert_eq!(r.status(), 200, "GET {path}");
        r.text().await.unwrap()
    }

    /// POST a form with the session's CSRF field added.
    pub async fn post(&self, path: &str, fields: &[(&str, &str)]) -> reqwest::Response {
        let mut body = format!("csrf={}", enc(&self.csrf));
        for (k, v) in fields {
            body.push_str(&format!("&{k}={}", enc(v)));
        }
        self.http
            .post(self.url(path))
            .header(COOKIE, &self.cookie)
            .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(body)
            .send()
            .await
            .unwrap()
    }

    pub async fn create_zone(&self) {
        let resp = self
            .post(
                "/zones",
                &[
                    ("name", "example.test"),
                    ("mname", "ns1.example.test."),
                    ("rname", "hostmaster.example.test."),
                ],
            )
            .await;
        assert_eq!(resp.status(), 303, "create zone");
    }

    pub async fn zone_index(&self) -> String {
        hidden(&self.page("/zones/example.test").await, "index")
    }

    pub async fn add_a(&self, name: &str, ip: &str) {
        let index = self.zone_index().await;
        let resp = self
            .post(
                "/zones/example.test/records",
                &[
                    ("index", &index),
                    ("type", "A"),
                    ("name", name),
                    ("value", ip),
                    ("ttl", ""),
                    ("note", ""),
                ],
            )
            .await;
        assert_eq!(resp.status(), 303, "add record");
    }

    /// The record index whose edit form is for `name`, and that form's page.
    pub async fn find_record(&self, name: &str) -> (usize, String) {
        for i in 0..20 {
            let page = self.page(&format!("/zones/example.test?edit={i}")).await;
            if page.contains(&format!("name=\"name\" value=\"{name}\"")) {
                return (i, page);
            }
        }
        panic!("no record {name} in the zone");
    }

    /// Submit the edit form of record `i` (name `www`, type A) with `index` and a new address.
    pub async fn edit_a(&self, i: usize, index: &str, ip: &str) -> reqwest::Response {
        self.post(
            &format!("/zones/example.test/records/{i}"),
            &[
                ("index", index),
                ("type", "A"),
                ("name", "www"),
                ("value", ip),
                ("ttl", ""),
                ("note", ""),
            ],
        )
        .await
    }
}
