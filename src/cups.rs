//! CUPS printer-sharing model — `cupsd.conf` directives, `prinps.conf`
//! queue definitions, PPD option defaults, and access-control checks.

use std::collections::BTreeMap;

/// cupsd.conf directive categories.
#[derive(Debug, Clone, PartialEq)]
pub enum Directive {
    /// `<Limit >`/`</Limit>` access block.
    LimitOpen {
        context: String,
    },
    LimitClose,
    /// `Order Allow,Deny` / `Allow from …` / `Deny from …`.
    Order {
        allow_first: bool,
    },
    Allow {
        sources: Vec<String>,
    },
    Deny {
        sources: Vec<String>,
    },
    /// `Port 631`, `Listen`, `ServerName`, etc — raw key/value.
    Setting {
        key: String,
        value: String,
    },
}

/// Parsed cupsd.conf.
#[derive(Debug, Clone, Default)]
pub struct CupsdConf {
    pub directives: Vec<Directive>,
    /// Flattened settings: key → value (last wins).
    pub settings: BTreeMap<String, String>,
}

/// Parse cupsd.conf. Directives are case-insensitive keywords; values
/// continue to end of line (comments `#` only at line start).
pub fn parse_cupsd(text: &str) -> CupsdConf {
    let mut c = CupsdConf::default();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        // <Limit CUPS-Get-Printers> etc.
        if line.starts_with("<Limit") || line.starts_with("<Location") {
            let tag_len = if line.starts_with("<Limit") { 6 } else { 9 };
            let ctx = line[tag_len..].trim_end_matches('>').trim().to_string();
            c.directives.push(Directive::LimitOpen { context: ctx });
            continue;
        }
        if line == "</Limit>" || line == "</Location>" {
            c.directives.push(Directive::LimitClose);
            continue;
        }
        // first token = directive, rest = args
        let mut it = line.splitn(2, char::is_whitespace);
        let key = it.next().unwrap_or("").to_lowercase();
        let val = it.next().unwrap_or("").trim().to_string();
        let d = match key.as_str() {
            "order" => Directive::Order {
                allow_first: val.to_lowercase().starts_with("allow"),
            },
            "allow" => Directive::Allow {
                sources: val
                    .split_whitespace()
                    .skip_while(|s| *s == "from")
                    .map(str::to_string)
                    .collect(),
            },
            "deny" => Directive::Deny {
                sources: val
                    .split_whitespace()
                    .skip_while(|s| *s == "from")
                    .map(str::to_string)
                    .collect(),
            },
            _ => Directive::Setting {
                key,
                value: val.clone(),
            },
        };
        if let Directive::Setting { key, value } = &d {
            c.settings.insert(key.clone(), value.clone());
        }
        c.directives.push(d);
    }
    c
}

impl CupsdConf {
    pub fn port(&self) -> Option<u16> {
        self.settings.get("port").and_then(|v| v.parse().ok())
    }
    pub fn listen(&self) -> Vec<String> {
        self.directives
            .iter()
            .filter_map(|d| match d {
                Directive::Setting { key, value } if key == "listen" => Some(value.clone()),
                _ => None,
            })
            .collect()
    }
    pub fn browsing(&self) -> bool {
        self.settings
            .get("browsing")
            .map(|v| v == "Yes")
            .unwrap_or(true)
    }
    pub fn web_interface(&self) -> bool {
        self.settings
            .get("webinterface")
            .map(|v| v == "Yes")
            .unwrap_or(true)
    }
    pub fn default_auth_type(&self) -> &str {
        self.settings
            .get("defaultauthtype")
            .map(String::as_str)
            .unwrap_or("Basic")
    }
    /// Web interface admin group.
    pub fn system_group(&self) -> &str {
        self.settings
            .get("systemgroup")
            .map(String::as_str)
            .unwrap_or("lpadmin")
    }
}

/// Access decision from Allow/Deny rules inside a Limit block.
/// `sources`: client host strings; `allow_first` from `Order`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Allowed,
    Denied,
}

/// Evaluate Allow/Deny directives (simplified: exact host, `*` wildcard,
/// `@LOCAL`, `@IF(name)` not modeled — kept raw).
pub fn evaluate_access(directives: &[Directive], client: &str) -> Access {
    let mut allow_first = true; // Order Allow,Deny is default
    let mut allows: Vec<&[String]> = Vec::new();
    let mut denies: Vec<&[String]> = Vec::new();
    // directives within current Limit context only — caller slices
    for d in directives {
        match d {
            Directive::Order { allow_first: af } => allow_first = *af,
            Directive::Allow { sources } => allows.push(sources),
            Directive::Deny { sources } => denies.push(sources),
            _ => {}
        }
    }
    let allow_match = allows
        .iter()
        .flat_map(|v| v.iter())
        .any(|s| source_matches(s, client));
    let deny_match = denies
        .iter()
        .flat_map(|v| v.iter())
        .any(|s| source_matches(s, client));
    // CUPS semantics: Order Allow,Deny defaults to deny unless allowed;
    // Order Deny,Allow defaults to allow unless denied.
    if allow_first {
        if allow_match {
            Access::Allowed
        } else {
            Access::Denied
        }
    } else if deny_match {
        Access::Denied
    } else {
        Access::Allowed
    }
}

fn source_matches(pattern: &str, client: &str) -> bool {
    match pattern {
        "*" | "all" => true,
        "@LOCAL" => is_local(client),
        p if p.starts_with('@') => false, // interface names not modeled
        p => {
            // exact or CIDR-ish prefix match
            client == p || client.starts_with(&format!("{p}.")) || client.starts_with(p)
        }
    }
}

fn is_local(client: &str) -> bool {
    client == "localhost" || client == "127.0.0.1" || client.starts_with("127.")
}

// ---------- printers.conf ----------

/// One `<Printer name>` / `<DefaultPrinter name>` block.
#[derive(Debug, Clone, Default)]
pub struct Printer {
    pub name: String,
    pub is_default: bool,
    /// `DeviceURI` e.g. `ipp://host/ipp/print`, `socket://`, `usb://`.
    pub device_uri: Option<String>,
    /// `Info` description.
    pub info: Option<String>,
    /// `Location`.
    pub location: Option<String>,
    /// `MakeAndModel`.
    pub make_model: Option<String>,
    /// `State`/`StateTime`.
    pub state: Option<String>,
    /// `Type` (flags: 1310720 = local queue etc — raw kept).
    pub ppd_file: Option<String>,
    /// PPD option defaults: `*cupsFilter`, `*PageSize`, custom `*Foo`.
    pub ppd: BTreeMap<String, String>,
    /// `Accepting`/`Shared`/`PrinterIsShared`.
    pub accepting: Option<bool>,
    pub shared: Option<bool>,
    pub line: usize,
}

/// Parsed printers.conf.
#[derive(Debug, Clone, Default)]
pub struct PrintersConf {
    pub printers: Vec<Printer>,
}

/// Parse printers.conf (`<Printer>`/`<DefaultPrinter>` blocks, `key value`).
pub fn parse_printers(text: &str) -> PrintersConf {
    let mut conf = PrintersConf::default();
    let mut cur: Option<usize> = None;
    for (i, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with("<DefaultPrinter") {
            let name = extract_tag_name(line, "DefaultPrinter");
            conf.printers.push(Printer {
                name,
                is_default: true,
                line: i + 1,
                ..Default::default()
            });
            cur = Some(conf.printers.len() - 1);
            continue;
        }
        if line.starts_with("<Printer") {
            let name = extract_tag_name(line, "Printer");
            conf.printers.push(Printer {
                name,
                line: i + 1,
                ..Default::default()
            });
            cur = Some(conf.printers.len() - 1);
            continue;
        }
        if line.starts_with("</") {
            cur = None;
            continue;
        }
        if let Some(idx) = cur {
            let p = &mut conf.printers[idx];
            // key value (first whitespace split; value may contain spaces)
            let mut it = line.splitn(2, char::is_whitespace);
            let key = it.next().unwrap_or("");
            let mut val = it.next().unwrap_or("").trim().to_string();
            if let Some(stripped) = val.strip_prefix('=') {
                val = stripped.trim().to_string();
            }
            match key {
                "DeviceURI" => p.device_uri = Some(val),
                "Info" => p.info = Some(val),
                "Location" => p.location = Some(val),
                "MakeAndModel" => p.make_model = Some(val),
                "State" => p.state = Some(val),
                "PPDFile" => p.ppd_file = Some(val),
                "Accepting" => p.accepting = Some(val == "Yes" || val == "true" || val == "1"),
                "Shared" | "PrinterIsShared" => {
                    p.shared = Some(val == "Yes" || val == "true" || val == "1")
                }
                k if k.starts_with('*') => {
                    p.ppd.insert(k.to_string(), val);
                }
                _ => {}
            }
        }
    }
    conf
}

fn extract_tag_name(line: &str, tag: &str) -> String {
    // `<Printer name>` or `<DefaultPrinter name>` — name may be quoted
    let after = &line[tag.len() + 1..];
    let name = after.trim().trim_end_matches('>').trim();
    name.trim_matches('"').to_string()
}

impl PrintersConf {
    pub fn get(&self, name: &str) -> Option<&Printer> {
        self.printers.iter().find(|p| p.name == name)
    }
    pub fn default_printer(&self) -> Option<&Printer> {
        self.printers.iter().find(|p| p.is_default)
    }
    /// Queues accepting jobs and shared.
    pub fn active_queues(&self) -> Vec<&Printer> {
        self.printers
            .iter()
            .filter(|p| p.accepting != Some(false) && p.shared != Some(false))
            .collect()
    }
}

/// Validate a printers.conf.
#[derive(Debug, Clone, PartialEq)]
pub enum PrinterIssue {
    MissingUri {
        printer: String,
    },
    MultipleDefaults,
    /// `usb://`/`serial:`/`beh://` backend URI sanity — warn on unknown scheme.
    UnknownScheme {
        printer: String,
        uri: String,
    },
    PpdMissing {
        printer: String,
    },
}

pub fn validate_printers(conf: &PrintersConf) -> Vec<PrinterIssue> {
    let mut issues = Vec::new();
    let defaults = conf.printers.iter().filter(|p| p.is_default).count();
    if defaults > 1 {
        issues.push(PrinterIssue::MultipleDefaults);
    }
    for p in &conf.printers {
        match &p.device_uri {
            None => issues.push(PrinterIssue::MissingUri {
                printer: p.name.clone(),
            }),
            Some(uri) => {
                let scheme = uri.split("://").next().unwrap_or(uri);
                if !matches!(
                    scheme,
                    "ipp"
                        | "ipps"
                        | "http"
                        | "https"
                        | "socket"
                        | "usb"
                        | "lpd"
                        | "beh"
                        | "serial"
                        | "dnssd"
                ) {
                    issues.push(PrinterIssue::UnknownScheme {
                        printer: p.name.clone(),
                        uri: uri.clone(),
                    });
                }
            }
        }
        if p.ppd_file.is_none() && p.ppd.is_empty() {
            issues.push(PrinterIssue::PpdMissing {
                printer: p.name.clone(),
            });
        }
    }
    issues
}

#[cfg(test)]
mod tests {
    use super::*;

    const CUPSD: &str = "\
# Listen on all interfaces
Port 631
Listen /var/run/cups/cups.sock
Browsing Yes
WebInterface Yes
DefaultAuthType Basic
SystemGroup lpadmin

<Location />
  Order Allow,Deny
  Allow from @LOCAL
  Deny from all
</Location>

<Location /admin>
  Order Deny,Allow
  Deny from all
  Allow from 192.168.1.0/24
</Location>
";

    const PRINTERS: &str = "\
<DefaultPrinter office-laser>
Info = Office Laser
DeviceURI = ipp://print.example.com:631/ipp/print
PPDFile = /etc/cups/ppd/office-laser.ppd
State = 3
StateTime = 1699999999
Type = 8425492
Accepting = Yes
Shared = Yes
*cupsFilter = \"application/vnd.cups-postscript 0 foomatic-rip\"
*PageSize = Letter
</DefaultPrinter>

<Printer color-inkjet>
Info = Color Inkjet
DeviceURI = usb://HP/DeskJet%202300?serial=XY123
MakeAndModel = HP DeskJet 2300
Accepting = No
Shared = No
</Printer>
";

    #[test]
    fn cupsd_parse() {
        let c = parse_cupsd(CUPSD);
        assert_eq!(c.port(), Some(631));
        assert_eq!(c.listen().len(), 1);
        assert!(c.browsing());
        assert!(c.web_interface());
        assert_eq!(c.default_auth_type(), "Basic");
        assert_eq!(c.system_group(), "lpadmin");
        // directives preserve order incl. Limit blocks
        assert!(c
            .directives
            .iter()
            .any(|d| matches!(d, Directive::LimitOpen { .. })));
        assert!(c
            .directives
            .iter()
            .any(|d| matches!(d, Directive::LimitClose)));
    }

    #[test]
    fn access_eval() {
        let c = parse_cupsd(CUPSD);
        // /Location block: Allow @LOCAL, Deny all, Order Allow,Deny
        // extract directives between first LimitOpen/LimitClose
        let mut in_block = false;
        let mut block = Vec::new();
        for d in &c.directives {
            match d {
                Directive::LimitOpen { .. } => {
                    in_block = true;
                    block.clear();
                }
                Directive::LimitClose => break, // first block only
                _ if in_block => block.push(d.clone()),
                _ => {}
            }
        }
        // block has Order Allow,Deny / Allow @LOCAL / Deny all
        assert_eq!(evaluate_access(&block, "localhost"), Access::Allowed);
        assert_eq!(evaluate_access(&block, "192.168.1.5"), Access::Denied);
    }

    #[test]
    fn printers_parse() {
        let c = parse_printers(PRINTERS);
        assert_eq!(c.printers.len(), 2);
        let d = c.default_printer().unwrap();
        assert_eq!(d.name, "office-laser");
        assert!(d.is_default);
        assert_eq!(
            d.device_uri.as_deref(),
            Some("ipp://print.example.com:631/ipp/print")
        );
        assert_eq!(d.ppd.get("*PageSize").map(String::as_str), Some("Letter"));
        assert_eq!(d.state.as_deref(), Some("3"));
        let q = c.get("color-inkjet").unwrap();
        assert_eq!(q.accepting, Some(false));
        assert_eq!(q.shared, Some(false));
        assert_eq!(c.active_queues().len(), 1);
    }

    #[test]
    fn printers_validate() {
        let c = parse_printers(PRINTERS);
        // color-inkjet has no PPD → issue; office has PPDFile
        let issues = validate_printers(&c);
        assert!(issues.iter().any(
            |i| matches!(i, PrinterIssue::PpdMissing { printer } if printer == "color-inkjet")
        ));
        // unknown scheme
        let bad = parse_printers("<Printer x>\nDeviceURI = foo://bar\n</Printer>\n");
        assert!(validate_printers(&bad)
            .iter()
            .any(|i| matches!(i, PrinterIssue::UnknownScheme { .. })));
    }
}
