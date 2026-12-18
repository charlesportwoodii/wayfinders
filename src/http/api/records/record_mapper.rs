use std::net::IpAddr;

use hickory_proto::rr::{Name, RData};

use super::{DnsRecord, RecordId, RecordInput, SrvData};
use crate::dns::Engine;
use crate::errors::ApiError;
use crate::http::ui::{NameInput, RecordKind};
use crate::overrides::Overrides;
use crate::validate::Validator;
use crate::zone::{Zone, ZoneRecord};

/// Converts between stored records and the API's record object.
pub struct RecordMapper;

impl RecordMapper {
    /// `ttl` that stands for the zone default, as Cloudflare's "automatic".
    pub const TTL_AUTO: u32 = 1;
    /// Largest TTL a record may carry (RFC 2181).
    pub const TTL_MAX: u32 = i32::MAX as u32;

    /// Every record of a zone: the editable ones, then the raw ones as read-only.
    pub fn from_zone(zone: &Zone) -> Vec<DnsRecord> {
        let mut out: Vec<DnsRecord> = zone.records.iter().map(Self::from_zone_record).collect();
        out.extend(zone.raw.iter().map(|r| {
            Self::with_id(DnsRecord {
                id: String::new(),
                name: Self::name_text(&r.name),
                kind: RecordKind::raw_kind(&r.text),
                content: r.text.clone(),
                ttl: Self::TTL_AUTO,
                comment: None,
                priority: None,
                data: None,
                read_only: true,
            })
        }));
        out
    }

    pub fn from_zone_record(r: &ZoneRecord) -> DnsRecord {
        let (content, priority, data) = match &r.data {
            RData::A(a) => (a.0.to_string(), None, None),
            RData::AAAA(a) => (a.0.to_string(), None, None),
            RData::CNAME(c) => (Self::name_text(&c.0), None, None),
            RData::NS(n) => (Self::name_text(&n.0), None, None),
            RData::MX(m) => (Self::name_text(&m.exchange), Some(m.preference), None),
            RData::SRV(s) => {
                let d = SrvData {
                    priority: s.priority,
                    weight: s.weight,
                    port: s.port,
                    target: Self::name_text(&s.target),
                };
                let content = format!("{} {} {}", d.weight, d.port, d.target);
                (content, None, Some(d))
            }
            other => (RecordKind::value_of(other), None, None),
        };
        Self::with_id(DnsRecord {
            id: String::new(),
            name: Self::name_text(&r.name),
            kind: RecordKind::kind_of(&r.data),
            content,
            ttl: r.ttl.unwrap_or(Self::TTL_AUTO),
            comment: r.note.clone(),
            priority,
            data,
            read_only: false,
        })
    }

    /// The zone record a full record input describes. `at` is the JSON Pointer of the input in
    /// the request body, for error messages.
    pub fn to_zone_record(
        input: &RecordInput,
        origin: &Name,
        at: &str,
    ) -> Result<ZoneRecord, ApiError> {
        let kind = Self::required(&input.kind, at, "type")?
            .trim()
            .to_ascii_uppercase();
        let raw_name = Self::required(&input.name, at, "name")?;
        let name = NameInput::normalize(&Self::relative_or_full(raw_name, origin), origin)
            .map_err(|e| ApiError::invalid(format!("{at}/name"), e.to_string()))?;
        let value = match kind.as_str() {
            "MX" => {
                let p = input.priority.ok_or_else(|| {
                    ApiError::invalid(format!("{at}/priority"), "MX needs a priority")
                })?;
                format!(
                    "{p} {}",
                    Self::target_text(Self::required(&input.content, at, "content")?)
                )
            }
            "SRV" => {
                let d = input
                    .data
                    .as_ref()
                    .ok_or_else(|| ApiError::invalid(format!("{at}/data"), "SRV needs data"))?;
                format!(
                    "{} {} {} {}",
                    d.priority,
                    d.weight,
                    d.port,
                    Self::target_text(&d.target)
                )
            }
            "CNAME" | "NS" => Self::target_text(Self::required(&input.content, at, "content")?),
            _ => Self::required(&input.content, at, "content")?.to_string(),
        };
        let data = RecordKind::parse_value(&kind, &value, origin)
            .map_err(|m| ApiError::invalid(format!("{at}/content"), m))?;
        Ok(ZoneRecord {
            name,
            ttl: Self::ttl(input.ttl, at)?,
            data,
            note: Self::comment(&input.comment),
        })
    }

    /// One record per name and address of the override list.
    pub fn from_overrides(o: &Overrides) -> Vec<DnsRecord> {
        o.entries
            .iter()
            .flat_map(|e| {
                e.names.iter().map(move |n| {
                    Self::with_id(DnsRecord {
                        id: String::new(),
                        name: Self::name_text(n),
                        kind: if e.ip.is_ipv4() { "A" } else { "AAAA" }.into(),
                        content: e.ip.to_string(),
                        ttl: Engine::OVERRIDE_TTL,
                        comment: e.note.clone(),
                        priority: None,
                        data: None,
                        read_only: false,
                    })
                })
            })
            .collect()
    }

    /// The override record a full record input describes: name, address and note.
    pub fn to_override(input: &RecordInput, at: &str) -> Result<DnsRecord, ApiError> {
        let raw = Self::required(&input.name, at, "name")?.trim();
        let bare = raw.strip_suffix('.').unwrap_or(raw).to_ascii_lowercase();
        if !Validator::is_hostname(&bare) {
            return Err(ApiError::invalid(
                format!("{at}/name"),
                format!("`{raw}` is not a host name"),
            ));
        }
        let content = Self::required(&input.content, at, "content")?.trim();
        let ip: IpAddr = content.parse().map_err(|_| {
            ApiError::invalid(
                format!("{at}/content"),
                format!("`{content}` is not an IP address"),
            )
        })?;
        let kind = if ip.is_ipv4() { "A" } else { "AAAA" };
        // The type follows the address, so a patch that moves an override to the other
        // address family needs no type.
        if let Some(k) = &input.kind
            && !k.eq_ignore_ascii_case("A")
            && !k.eq_ignore_ascii_case("AAAA")
        {
            return Err(ApiError::invalid(
                format!("{at}/type"),
                "an override is type A or AAAA",
            ));
        }
        if input.priority.is_some() || input.data.is_some() {
            return Err(ApiError::invalid(
                at.to_string(),
                "an override has no priority or data",
            ));
        }
        if let Some(t) = input.ttl
            && t != Engine::OVERRIDE_TTL
            && t != Self::TTL_AUTO
        {
            return Err(ApiError::invalid(
                format!("{at}/ttl"),
                format!("override TTL is fixed at {}", Engine::OVERRIDE_TTL),
            ));
        }
        let note = Self::comment(&input.comment);
        if note
            .as_deref()
            .is_some_and(|n| n.contains(['#', '\n', '\r']))
        {
            return Err(ApiError::invalid(
                format!("{at}/comment"),
                "a comment can't hold `#` or a line break",
            ));
        }
        Ok(Self::with_id(DnsRecord {
            id: String::new(),
            name: bare,
            kind: kind.into(),
            content: ip.to_string(),
            ttl: Engine::OVERRIDE_TTL,
            comment: note,
            priority: None,
            data: None,
            read_only: false,
        }))
    }

    /// A name without its trailing dot.
    pub fn name_text(n: &Name) -> String {
        let s = n.to_lowercase().to_ascii();
        s.strip_suffix('.').unwrap_or(&s).to_string()
    }

    fn with_id(mut r: DnsRecord) -> DnsRecord {
        r.id = RecordId::of(&r);
        r
    }

    /// A full name sent without its trailing dot is still full: `host.example.test` in
    /// `example.test` stays itself; `host` is relative.
    fn relative_or_full(input: &str, origin: &Name) -> String {
        let s = input.trim();
        let o = Self::name_text(origin);
        let lower = s.to_ascii_lowercase();
        if !s.ends_with('.') && (lower == o || lower.ends_with(&format!(".{o}"))) {
            format!("{s}.")
        } else {
            s.to_string()
        }
    }

    /// A target name as the UI's record form reads it: a name with a dot is full, with or
    /// without the trailing dot.
    fn target_text(s: &str) -> String {
        s.trim().to_string()
    }

    fn required<'a>(v: &'a Option<String>, at: &str, field: &str) -> Result<&'a str, ApiError> {
        v.as_deref()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| {
                ApiError::invalid(format!("{at}/{field}"), format!("{field} is required"))
            })
    }

    fn ttl(ttl: Option<u32>, at: &str) -> Result<Option<u32>, ApiError> {
        match ttl {
            None | Some(Self::TTL_AUTO) => Ok(None),
            Some(t) if t <= Self::TTL_MAX => Ok(Some(t)),
            Some(_) => Err(ApiError::invalid(format!("{at}/ttl"), "ttl is too large")),
        }
    }

    fn comment(c: &Option<String>) -> Option<String> {
        c.as_deref()
            .map(|s| s.trim().replace(['\r', '\n'], " "))
            .filter(|s| !s.is_empty())
    }
}
