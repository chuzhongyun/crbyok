//! Built-in personal data (PII) detectors with strict checksum & boundary validation
//! to minimize false positives in source code and logs.
use std::sync::OnceLock;

use regex::Regex;

use super::{Finder, Span};

fn email_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"\b[A-Za-z0-9._%+\-]{1,64}@[A-Za-z0-9.\-]{1,253}\.[A-Za-z]{2,24}\b")
            .expect("email regex must compile")
    })
}

fn cn_phone_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?:\+86[-\s]?)?1[3-9]\d(?:[-\s]?\d{4}){2}").expect("phone regex must compile")
    })
}

fn cn_id_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"[1-9]\d{5}(?:19|20)\d{2}(?:0[1-9]|1[0-2])(?:0[1-9]|[12]\d|3[01])\d{3}[0-9Xx]")
            .expect("cn id regex must compile")
    })
}

fn bank_card_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?:4\d{3}|5[1-5]\d{2}|62\d{2}|3[47]\d{2})(?:[-\s]?\d{4}){2,3}(?:[-\s]?\d{1,3})?",
        )
        .expect("bank card regex must compile")
    })
}

fn private_ipv4_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"\b(?:10\.(?:\d{1,3}\.){2}\d{1,3}|192\.168\.\d{1,3}\.\d{1,3}|172\.(?:1[6-9]|2\d|3[01])\.\d{1,3}\.\d{1,3})\b",
        )
        .expect("private ipv4 regex must compile")
    })
}

fn zh_nickname_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?:小|老|阿)[王李张刘陈杨黄赵周吴徐孙马朱胡郭何高林罗郑梁谢宋唐许邓冯韩曹曾彭萧蔡潘田董袁于余叶蒋杜苏魏程吕丁沈任姚卢傅钟姜崔谭廖范汪陆金石戴贾韦夏邱方侯邹熊孟秦白江阎薛尹段雷黎史龙陶贺顾毛郝龚邵万钱严覃武戚莫孔向汤]")
            .expect("zh nickname regex must compile")
    })
}

pub(super) fn find_spans(text: &str, names_by_model: bool, out: &mut Vec<Span>) {
    for m in email_regex().find_iter(text) {
        let value = m.as_str();
        if is_benign_email(value) {
            continue;
        }
        out.push(Span {
            start: m.start(),
            end: m.end(),
            kind: "EMAIL".to_owned(),
            finder: Finder::Rule,
            is_secret: false,
        });
    }

    for m in cn_phone_regex().find_iter(text) {
        if !numeric_boundary(text, m.start(), m.end()) {
            continue;
        }
        let digits: String = m.as_str().chars().filter(|c| c.is_ascii_digit()).collect();
        let local = digits.strip_prefix("86").unwrap_or(&digits);
        if local.len() == 11 {
            out.push(Span {
                start: m.start(),
                end: m.end(),
                kind: "PHONE".to_owned(),
                finder: Finder::Rule,
                is_secret: false,
            });
        }
    }

    for m in cn_id_regex().find_iter(text) {
        if !numeric_boundary(text, m.start(), m.end()) {
            continue;
        }
        if valid_cn_id_checksum(m.as_str()) {
            out.push(Span {
                start: m.start(),
                end: m.end(),
                kind: "ID_CARD".to_owned(),
                finder: Finder::Rule,
                is_secret: false,
            });
        }
    }

    for m in bank_card_regex().find_iter(text) {
        if !numeric_boundary(text, m.start(), m.end()) {
            continue;
        }
        let digits: Vec<u8> = m
            .as_str()
            .bytes()
            .filter(|b| b.is_ascii_digit())
            .map(|b| b - b'0')
            .collect();
        if (15..=19).contains(&digits.len()) && valid_luhn(&digits) {
            out.push(Span {
                start: m.start(),
                end: m.end(),
                kind: "BANK_CARD".to_owned(),
                finder: Finder::Rule,
                is_secret: false,
            });
        }
    }

    for m in private_ipv4_regex().find_iter(text) {
        if valid_ipv4_octets(m.as_str()) {
            out.push(Span {
                start: m.start(),
                end: m.end(),
                kind: "IP".to_owned(),
                finder: Finder::Rule,
                is_secret: false,
            });
        }
    }

    // When the local NER model is off, detect common Chinese nicknames (e.g. 小王 / 老李)
    // when surrounded by non-Han context so ordinary compounds are not misclassified.
    if !names_by_model {
        for m in zh_nickname_regex().find_iter(text) {
            let left_han = text[..m.start()].chars().next_back().is_some_and(is_han);
            let right_han = text[m.end()..].chars().next().is_some_and(is_han);
            if !left_han && !right_han {
                out.push(Span {
                    start: m.start(),
                    end: m.end(),
                    kind: "PERSON".to_owned(),
                    finder: Finder::Rule,
                    is_secret: false,
                });
            }
        }
    }
}

fn is_benign_email(email: &str) -> bool {
    let lower = email.to_ascii_lowercase();
    let Some((_, domain)) = lower.split_once('@') else {
        return true;
    };
    matches!(
        domain,
        "example.com"
            | "example.org"
            | "example.net"
            | "localhost"
            | "test.com"
            | "invalid"
            | "users.noreply.github.com"
    ) || domain.ends_with(".example.com")
        || domain.ends_with(".local")
}

fn numeric_boundary(text: &str, start: usize, end: usize) -> bool {
    let left_ok = text[..start]
        .chars()
        .next_back()
        .is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_' && c != '.');
    let right_ok = text[end..]
        .chars()
        .next()
        .is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_' && c != '.');
    left_ok && right_ok
}

/// ISO 7064:1983 MOD 11-2 checksum for 18-digit Chinese resident ID numbers.
fn valid_cn_id_checksum(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.len() != 18 {
        return false;
    }
    const WEIGHTS: [u32; 17] = [7, 9, 10, 5, 8, 4, 2, 1, 6, 3, 7, 9, 10, 5, 8, 4, 2];
    const CHECKS: [u8; 11] = *b"10X98765432";
    let mut sum = 0u32;
    for i in 0..17 {
        if !bytes[i].is_ascii_digit() {
            return false;
        }
        sum += u32::from(bytes[i] - b'0') * WEIGHTS[i];
    }
    CHECKS[(sum % 11) as usize] == bytes[17].to_ascii_uppercase()
}

fn valid_luhn(digits: &[u8]) -> bool {
    let mut sum = 0u32;
    let mut double = false;
    for &d in digits.iter().rev() {
        let mut v = u32::from(d);
        if double {
            v *= 2;
            if v > 9 {
                v -= 9;
            }
        }
        sum += v;
        double = !double;
    }
    sum.is_multiple_of(10)
}

fn valid_ipv4_octets(ip: &str) -> bool {
    ip.split('.').all(|part| part.parse::<u8>().is_ok())
}

fn is_han(c: char) -> bool {
    ('\u{4E00}'..='\u{9FFF}').contains(&c)
}
