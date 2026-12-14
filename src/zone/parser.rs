use std::str::FromStr;

use hickory_proto::rr::{Name, RData, RecordType};
use hickory_proto::serialize::txt::{Parser, parse_ttl};

use super::line::Line;
use super::{RawRecord, SoaFields, Zone, ZoneRecord};
use crate::errors::ZoneError;

pub(super) struct ZoneParser;

impl ZoneParser {
    /// Record types the UI can edit. Everything else is kept as a `RawRecord`.
    fn is_ui_type(t: RecordType) -> bool {
        matches!(
            t,
            RecordType::A
                | RecordType::AAAA
                | RecordType::CNAME
                | RecordType::TXT
                | RecordType::MX
                | RecordType::SRV
                | RecordType::NS
        )
    }

    /// Split zone text into logical lines. Quotes, `;` comments and `( )` follow RFC 1035.
    fn scan(text: &str) -> Vec<Line> {
        let mut out = Vec::new();
        let mut depth = 0usize;
        let mut cur: Option<Line> = None;
        for physical in text.lines() {
            let mut tokens: Vec<String> = Vec::new();
            let mut tok = String::new();
            let mut comment = None;
            let mut in_quote = false;
            let mut chars = physical.char_indices();
            while let Some((i, c)) = chars.next() {
                if in_quote {
                    tok.push(c);
                    if c == '\\' {
                        if let Some((_, n)) = chars.next() {
                            tok.push(n);
                        }
                    } else if c == '"' {
                        in_quote = false;
                    }
                    continue;
                }
                match c {
                    '"' => {
                        in_quote = true;
                        tok.push(c);
                    }
                    ';' => {
                        comment =
                            Some(physical[i + 1..].trim_start_matches(';').trim().to_string());
                        break;
                    }
                    '(' | ')' => {
                        if !tok.is_empty() {
                            tokens.push(std::mem::take(&mut tok));
                        }
                        if c == '(' {
                            depth += 1;
                        } else {
                            depth = depth.saturating_sub(1);
                        }
                    }
                    c if c.is_whitespace() => {
                        if !tok.is_empty() {
                            tokens.push(std::mem::take(&mut tok));
                        }
                    }
                    c => tok.push(c),
                }
            }
            if !tok.is_empty() {
                tokens.push(tok);
            }
            match cur.as_mut() {
                Some(line) => {
                    line.multi_line = true;
                    line.tokens.extend(tokens);
                    if comment.is_some() {
                        line.comment = comment;
                    }
                }
                None => {
                    cur = Some(Line {
                        tokens,
                        comment,
                        blank_owner: physical.starts_with(char::is_whitespace),
                        text: physical.trim().to_string(),
                        multi_line: false,
                    });
                }
            }
            if depth == 0
                && let Some(line) = cur.take()
                && !line.tokens.is_empty()
            {
                out.push(line);
            }
        }
        if let Some(line) = cur
            && !line.tokens.is_empty()
        {
            out.push(line);
        }
        out
    }

    fn is_class(t: &str) -> bool {
        ["IN", "CH", "HS"].iter().any(|c| t.eq_ignore_ascii_case(c))
    }

    /// Skip TTL and class tokens. Returns the explicit TTL, the type token and the rdata tokens.
    fn split_header(rest: &[String]) -> Option<(Option<u32>, String, &[String])> {
        let mut ttl = None;
        for (i, t) in rest.iter().enumerate() {
            if let Ok(v) = parse_ttl(t) {
                ttl = Some(v);
            } else if !Self::is_class(t) {
                return Some((ttl, t.to_ascii_uppercase(), &rest[i + 1..]));
            }
        }
        None
    }

    /// Type of a raw record text line. The text always starts with the owner name.
    pub(super) fn type_of(text: &str) -> RecordType {
        let Some(line) = Self::scan(text).into_iter().next() else {
            return RecordType::Unknown(u16::MAX);
        };
        line.tokens
            .get(1..)
            .and_then(Self::split_header)
            .and_then(|(_, t, _)| RecordType::from_str(&t).ok())
            .unwrap_or(RecordType::Unknown(u16::MAX))
    }

    fn absolute(token: &str, origin: &Name) -> Result<Name, ZoneError> {
        let mut name = if token == "@" {
            origin.clone()
        } else {
            Name::parse(token, Some(origin)).map_err(|e| ZoneError::Parse(e.to_string()))?
        };
        name.set_fqdn(true);
        Ok(name.to_lowercase())
    }

    fn parse_origin(origin: &str) -> Result<Name, ZoneError> {
        let mut name = Name::from_str(origin).map_err(|e| ZoneError::Parse(e.to_string()))?;
        name.set_fqdn(true);
        Ok(name.to_lowercase())
    }

    /// Rdata of one record line, parsed on its own so a note can find its record.
    fn rdata_of(
        origin: &Name,
        owner: &Name,
        rtype: &str,
        rdata: &[String],
    ) -> Result<RData, ZoneError> {
        let src = format!(
            "$ORIGIN {origin}\n$TTL 1\n{owner} IN {rtype} {}\n",
            rdata.join(" ")
        );
        let (_, map) = Parser::new(src, None, Some(origin.clone()))
            .parse()
            .map_err(|e| ZoneError::Parse(e.to_string()))?;
        map.values()
            .flat_map(|rs| rs.records_without_rrsigs())
            .next()
            .map(|r| r.data.clone())
            .ok_or_else(|| ZoneError::Parse("record line has no record".to_string()))
    }

    pub(super) fn parse(origin: &str, text: &str) -> Result<Zone, ZoneError> {
        let origin = Self::parse_origin(origin)?;

        // Scan lines: refuse $INCLUDE / $GENERATE, collect raw records and notes.
        let mut cur_origin = origin.clone();
        let mut prev_owner = origin.clone();
        let mut raw = Vec::new();
        let mut notes: Vec<(Name, RData, String)> = Vec::new();
        // Comment-free, single-line copy of the text for hickory. It rejects `@` in rdata,
        // so `@` there becomes the current origin.
        let mut normalized = String::with_capacity(text.len());
        for line in Self::scan(text) {
            let first = line.tokens[0].as_str();
            if first.starts_with('$') {
                let directive = first.to_ascii_uppercase();
                match directive.as_str() {
                    "$INCLUDE" | "$GENERATE" => {
                        return Err(ZoneError::Unsupported(format!(
                            "{directive} is not supported"
                        )));
                    }
                    "$ORIGIN" => {
                        let arg = line
                            .tokens
                            .get(1)
                            .ok_or_else(|| ZoneError::Parse("$ORIGIN needs a name".to_string()))?;
                        cur_origin = Self::absolute(arg, &cur_origin)?;
                    }
                    _ => {}
                }
                normalized.push_str(&line.tokens.join(" "));
                normalized.push('\n');
                continue;
            }
            let (owner, rest) = if line.blank_owner {
                (prev_owner.clone(), &line.tokens[..])
            } else {
                (Self::absolute(first, &cur_origin)?, &line.tokens[1..])
            };
            prev_owner = owner.clone();
            let rest_n: Vec<String> = rest
                .iter()
                .map(|t| {
                    if t == "@" {
                        cur_origin.to_string()
                    } else {
                        t.clone()
                    }
                })
                .collect();
            let rest = &rest_n[..];
            if line.blank_owner {
                normalized.push(' ');
            } else {
                normalized.push_str(first);
                normalized.push(' ');
            }
            normalized.push_str(&rest.join(" "));
            normalized.push('\n');
            let Some((_, rtype_text, rdata)) = Self::split_header(rest) else {
                // hickory reports the real error below
                continue;
            };
            let Ok(rtype) = RecordType::from_str(&rtype_text) else {
                continue;
            };
            if rtype == RecordType::SOA {
                continue;
            }
            if !Self::is_ui_type(rtype) {
                let text = if line.multi_line {
                    format!("{owner} {}", rest.join(" "))
                } else if line.blank_owner {
                    format!("{owner} {}", line.text)
                } else {
                    line.text.clone()
                };
                raw.push(RawRecord { name: owner, text });
            } else if let Some(note) = line.comment.filter(|c| !c.is_empty()) {
                let data = Self::rdata_of(&cur_origin, &owner, &rtype_text, rdata)?;
                notes.push((owner, data, note));
            }
        }

        let (_, map) = Parser::new(normalized, None, Some(origin.clone()))
            .parse()
            .map_err(|e| ZoneError::Parse(e.to_string()))?;

        let mut soa = None;
        let mut found = Vec::new();
        for record in map.values().flat_map(|rs| rs.records_without_rrsigs()) {
            match &record.data {
                RData::SOA(s) => {
                    soa = Some(SoaFields {
                        mname: s.mname.to_lowercase(),
                        rname: s.rname.to_lowercase(),
                        serial: s.serial,
                        refresh: u32::try_from(s.refresh).unwrap_or(0),
                        retry: u32::try_from(s.retry).unwrap_or(0),
                        expire: u32::try_from(s.expire).unwrap_or(0),
                        minimum: s.minimum,
                        ttl: record.ttl,
                    });
                }
                data if Self::is_ui_type(data.record_type()) => {
                    found.push((record.name.to_lowercase(), record.ttl, data.clone()))
                }
                _ => {}
            }
        }
        let soa = soa.ok_or(ZoneError::MissingSoa)?;

        let mut records: Vec<ZoneRecord> = found
            .into_iter()
            .map(|(name, ttl, data)| ZoneRecord {
                name,
                ttl: (ttl != soa.ttl).then_some(ttl),
                data,
                note: None,
            })
            .collect();
        for (name, data, note) in notes {
            if let Some(r) = records
                .iter_mut()
                .find(|r| r.note.is_none() && r.name == name && r.data == data)
            {
                r.note = Some(note);
            }
        }

        Ok(Zone {
            origin,
            soa,
            records,
            raw,
        })
    }
}
