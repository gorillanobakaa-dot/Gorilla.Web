//! What a person chose for the window, kept in one small text file: `name=value`, one per line.
//! Nothing else goes in it: no pages, no searches, no history.

use std::io::Read;
use std::path::Path;

use web_core::{Options, DEFAULT_PROVIDER, DEFAULT_USER_AGENT, PHONE_USER_AGENT};

/// The file is a few short lines. More than this is not read.
const MOST_BYTES: u64 = 4096;
/// Longest user agent text accepted.
pub const LONGEST_AGENT: usize = 300;
/// Text sizes offered, in percent.
pub const SIZES: &[u16] = &[100, 125, 150, 200];
/// Search engines offered, with the names people know. Google is left out: it answers this program
/// only with a bot check.
pub const ENGINES: &[(&str, &str)] = &[
    (DEFAULT_PROVIDER, ""),
    ("duckduckgo", "DuckDuckGo"),
    ("brave", "Brave"),
    ("bing", "Bing"),
    ("seznam", "Seznam"),
    ("wikipedia", "Wikipedia"),
    ("marginalia", "Marginalia"),
];

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Colours {
    System,
    Light,
    Dark,
}

/// Who the program says it is. The two kept ones follow the program's own version.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Agent {
    Computer,
    Phone,
    Own,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub size: u16,
    pub engine: &'static str,
    pub cookies: bool,
    pub colours: Colours,
    pub agent: Agent,
    /// The person's own text, also kept while another one is chosen.
    pub own_agent: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { size: 100, engine: DEFAULT_PROVIDER, cookies: false, colours: Colours::System, agent: Agent::Computer, own_agent: String::new() }
    }
}

/// Text that can be sent as a user agent: plain characters, on one line.
pub fn usable_agent(text: &str) -> bool {
    !text.trim().is_empty() && text.len() <= LONGEST_AGENT && text.bytes().all(|b| (0x20..0x7f).contains(&b))
}

impl Settings {
    /// A line that is missing, unknown or wrong leaves that one choice as it comes.
    pub fn parse(text: &str) -> Settings {
        let mut s = Settings::default();
        for (name, value) in text.lines().filter_map(|l| l.split_once('=')) {
            match (name.trim(), value.trim()) {
                ("size", v) => {
                    if let Ok(n) = v.parse::<u16>() {
                        s.size = n.clamp(50, 300);
                    }
                }
                ("search", v) => {
                    if let Some((id, _)) = ENGINES.iter().find(|(id, _)| *id == v) {
                        s.engine = id;
                    }
                }
                ("cookies", v) => s.cookies = v == "on",
                ("colours", "light") => s.colours = Colours::Light,
                ("colours", "dark") => s.colours = Colours::Dark,
                ("user-agent", "phone") => s.agent = Agent::Phone,
                ("user-agent", "own") => s.agent = Agent::Own,
                ("own-user-agent", v) if usable_agent(v) => s.own_agent = v.to_string(),
                _ => {}
            }
        }
        s
    }

    fn text(&self) -> String {
        let colours = match self.colours {
            Colours::System => "system",
            Colours::Light => "light",
            Colours::Dark => "dark",
        };
        let agent = match self.agent {
            Agent::Computer => "computer",
            Agent::Phone => "phone",
            Agent::Own => "own",
        };
        let own = if usable_agent(&self.own_agent) { self.own_agent.trim() } else { "" };
        format!(
            "size={}\nsearch={}\ncookies={}\ncolours={colours}\nuser-agent={agent}\nown-user-agent={own}\n",
            self.size,
            self.engine,
            if self.cookies { "on" } else { "off" },
        )
    }

    pub fn load(path: &Path) -> Settings {
        let mut bytes = Vec::new();
        match std::fs::File::open(path).and_then(|f| f.take(MOST_BYTES).read_to_end(&mut bytes)) {
            Ok(_) => Settings::parse(&String::from_utf8_lossy(&bytes)),
            Err(_) => Settings::default(),
        }
    }

    /// Written beside and then renamed, so that a computer switched off meanwhile leaves the old file.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let new = path.with_extension("new");
        std::fs::write(&new, self.text())?;
        std::fs::rename(&new, path)
    }

    /// What is sent: an own text that cannot be sent is never used.
    pub fn user_agent(&self) -> &str {
        match self.agent {
            Agent::Phone => PHONE_USER_AGENT,
            Agent::Own if usable_agent(&self.own_agent) => self.own_agent.trim(),
            _ => DEFAULT_USER_AGENT,
        }
    }

    pub fn apply(&self, options: &mut Options) {
        options.cookies = self.cookies;
        options.user_agent = self.user_agent().to_string();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choices_are_there_after_closing() {
        let folder = std::env::temp_dir().join(format!("gorilla-web-settings-{}", std::process::id()));
        let path = folder.join("deeper").join("settings.txt");
        assert_eq!(Settings::load(&path), Settings::default());
        let chosen = Settings {
            size: 150,
            engine: "brave",
            cookies: true,
            colours: Colours::Dark,
            agent: Agent::Own,
            own_agent: "Mozilla/5.0 (a=b) Mine/1".into(),
        };
        chosen.save(&path).unwrap();
        assert_eq!(Settings::load(&path), chosen);
        // A second save replaces the first.
        Settings { size: 200, ..chosen.clone() }.save(&path).unwrap();
        assert_eq!(Settings::load(&path).size, 200);
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(path.parent().unwrap()).unwrap();
        std::fs::remove_dir(&folder).unwrap();
    }

    #[test]
    fn a_damaged_file_never_stops_the_window() {
        assert_eq!(Settings::parse("\0\u{fffd}garbage\nsize=huge\nsearch=google\ncolours=pink\n=\n"), Settings::default());
        assert_eq!(Settings::parse("size=9").size, 50);
        // One bad line does not lose the others.
        let s = Settings::parse("size=x\ncookies=on\ncolours=light");
        assert!(s.cookies && s.colours == Colours::Light && s.size == 100);
    }

    #[test]
    fn an_own_user_agent_is_sent_only_if_it_can_be() {
        let mut options = Options::default();
        let mut s = Settings { agent: Agent::Own, own_agent: "Mine/1".into(), ..Settings::default() };
        s.apply(&mut options);
        assert_eq!(options.user_agent, "Mine/1");
        for bad in ["", "   ", "a\nb: c", "caf\u{e9}", &"x".repeat(LONGEST_AGENT + 1)] {
            s.own_agent = bad.into();
            s.apply(&mut options);
            assert_eq!(options.user_agent, DEFAULT_USER_AGENT, "{bad:?}");
        }
        s.agent = Agent::Phone;
        s.apply(&mut options);
        assert_eq!(options.user_agent, PHONE_USER_AGENT);
    }

    #[test]
    fn every_engine_offered_exists() {
        assert!(ENGINES.iter().all(|(id, _)| web_core::PROVIDERS.contains(id)));
    }
}
