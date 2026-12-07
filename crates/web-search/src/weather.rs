//! The weather of a place, from the open data of Open-Meteo: numbers, not pages about weather.

use url::Url;
use web_net::Client;
use web_policy::{Failure, Status};

use crate::words::{fold, is_common, language, plain_words};
use crate::{check, with_query, Hit, Provider, Query, SearchFuture};

pub struct OpenMeteo;

const WEATHER: &[&str] = &["weather", "forecast", "vreme", "vremea", "meteo", "prognoza", "vremii"];
const TEMPERATURE: &[&str] = &["temperature", "temperatura", "temperaturi", "grade", "degrees"];
/// Words about time or the question, not about the place.
const ASIDE: &[&str] = &[
    "today", "tonight", "tomorrow", "current", "currently", "outside", "week", "weekend", "next", "hot", "cold", "like", "right", "s", "azi", "astazi",
    "maine", "diseara", "afara", "saptamana", "zile", "days", "curenta", "actuala", "ora", "hour", "moment",
];
/// With one of these the query is about a thing or a subject, not about a place.
const SUBJECT: &[&str] = &["station", "statie", "statia", "app", "api", "arduino", "channel", "satellite", "sensor", "senzor", "balloon", "widget", "python", "cpu", "gpu"];
const NOW: &[&str] = &["now", "today", "tonight", "tomorrow", "current", "currently", "outside", "acum", "azi", "astazi", "maine", "afara"];

/// The place, when a query asks for the weather of one and for nothing else.
pub fn place(query: &str) -> Option<String> {
    let words = plain_words(query);
    let has = |list: &[&str]| words.iter().any(|w| list.contains(&w.as_str()));
    // "temperature" alone may be about an oven.
    let located = words.iter().any(|w| matches!(w.as_str(), "in" | "at" | "la"));
    if has(SUBJECT) || !(has(WEATHER) || (has(TEMPERATURE) && (located || has(NOW)))) {
        return None;
    }
    let mut rest: Vec<(String, bool)> = Vec::new();
    for word in query.split(|c: char| c.is_whitespace() || matches!(c, ',' | '?' | '!')) {
        let word = word.trim_matches(|c: char| !c.is_alphanumeric());
        let word = word.strip_suffix("'s").unwrap_or(word);
        let plain = fold(word);
        if !plain.is_empty() && ![WEATHER, TEMPERATURE, ASIDE].iter().any(|l| l.contains(&plain.as_str())) {
            rest.push((word.to_string(), is_common(&plain)));
        }
    }
    // Small words stay inside a name, as in "Rio de Janeiro".
    let first = rest.iter().position(|w| !w.1)?;
    let last = rest.iter().rposition(|w| !w.1)?;
    let name: Vec<&str> = rest[first..=last].iter().map(|w| w.0.as_str()).collect();
    (name.len() <= 4).then(|| name.join(" "))
}

/// The sky, after the WMO code table Open-Meteo documents.
fn sky(code: i64, romanian: bool) -> &'static str {
    let (ro, en) = match code {
        0 => ("senin", "clear"),
        1 => ("mai mult senin", "mostly clear"),
        2 => ("parțial noros", "partly cloudy"),
        3 => ("noros", "overcast"),
        45 | 48 => ("ceață", "fog"),
        51..=57 => ("burniță", "drizzle"),
        61..=67 => ("ploaie", "rain"),
        71..=77 => ("ninsoare", "snow"),
        80..=82 => ("averse de ploaie", "rain showers"),
        85 | 86 => ("averse de ninsoare", "snow showers"),
        95..=99 => ("furtună", "thunderstorm"),
        _ => ("cer necunoscut", "sky unknown"),
    };
    if romanian { ro } else { en }
}

#[derive(Debug, PartialEq)]
struct Spot {
    name: String,
    latitude: f64,
    longitude: f64,
}

/// The first place that has the asked name and people in it.
fn spot(json: &str, asked: &str) -> Option<Spot> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    value.get("results")?.as_array()?.iter().find_map(|r| {
        let name = r["name"].as_str()?;
        if !plain_words(name).join(" ").starts_with(&plain_words(asked).join(" ")) || r["population"].as_i64().unwrap_or(0) < 500 {
            return None;
        }
        let parts = [Some(name), r["admin1"].as_str().filter(|a| *a != name), r["country"].as_str()];
        Some(Spot {
            name: parts.into_iter().flatten().collect::<Vec<_>>().join(", "),
            latitude: r["latitude"].as_f64()?,
            longitude: r["longitude"].as_f64()?,
        })
    })
}

fn report(json: &str, spot: &Spot, url: &Url, romanian: bool) -> Option<Hit> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    let (now, daily) = (value.get("current")?, value.get("daily")?);
    let say = |ro: &'static str, en: &'static str| if romanian { ro } else { en };
    let time = now["time"].as_str()?.replace('T', " ");
    let mut text = format!(
        "{} {:.0} °C, {} {:.0} km/h; {} {time}.",
        say("se simte ca", "feels like"),
        now["apparent_temperature"].as_f64()?,
        say("vânt", "wind"),
        now["wind_speed_10m"].as_f64()?,
        say("ora locală", "local time"),
    );
    let days = daily["time"].as_array()?;
    for (n, day) in days.iter().enumerate() {
        let number = |key: &str| daily[key][n].as_f64();
        text.push_str(&format!(
            " {}: {:.0}...{:.0} °C, {}, {} {:.0}%.",
            match n {
                0 => say("azi", "today"),
                1 => say("mâine", "tomorrow"),
                _ => day.as_str()?,
            },
            number("temperature_2m_min")?,
            number("temperature_2m_max")?,
            sky(daily["weather_code"][n].as_i64()?, romanian),
            say("șanse de precipitații", "chance of rain or snow"),
            number("precipitation_probability_max").unwrap_or(0.0),
        ));
    }
    Some(Hit {
        title: format!("{}: {:.1} °C {}, {}", spot.name, now["temperature_2m"].as_f64()?, say("acum", "now"), sky(now["weather_code"].as_i64()?, romanian)),
        url: url.to_string(),
        site: "open-meteo.com".into(),
        snippet: text,
    })
}

impl Provider for OpenMeteo {
    fn id(&self) -> &'static str {
        "open-meteo"
    }
    fn operator(&self) -> &'static str {
        "Open-Meteo (open-meteo.com, weather data under CC BY 4.0)"
    }
    fn fits(&self, query: &Query) -> bool {
        place(&query.words).is_some()
    }
    fn search<'a>(&'a self, client: &'a Client, query: &'a Query) -> SearchFuture<'a> {
        Box::pin(async move {
            let Some(asked) = place(&query.words) else { return Ok(Vec::new()) };
            let language = language(&query.words);
            let shape = || Failure::new(Status::UnsupportedContent, "the provider's JSON has an unexpected shape");
            let url = with_query(
                "https://geocoding-api.open-meteo.com/v1/search",
                &[("name", asked.as_str()), ("count", "5"), ("language", language), ("format", "json")],
            );
            let page = client.get(&url).await?;
            check(&page)?;
            let Some(spot) = spot(&page.body, &asked) else { return Ok(Vec::new()) };
            let (latitude, longitude) = (spot.latitude.to_string(), spot.longitude.to_string());
            let url = with_query(
                "https://api.open-meteo.com/v1/forecast",
                &[
                    ("latitude", latitude.as_str()),
                    ("longitude", longitude.as_str()),
                    ("current", "temperature_2m,apparent_temperature,weather_code,wind_speed_10m"),
                    ("daily", "weather_code,temperature_2m_min,temperature_2m_max,precipitation_probability_max"),
                    ("forecast_days", "3"),
                    ("timezone", "auto"),
                ],
            );
            let page = client.get(&url).await?;
            check(&page)?;
            Ok(vec![report(&page.body, &spot, &url, language == "ro").ok_or_else(shape)?])
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_questions_about_the_weather_of_a_place() {
        for (query, expected) in [
            ("ce temperatura este in londra acum?", Some("londra")),
            ("vremea mâine la Cluj", Some("Cluj")),
            ("What's the weather like in New York today?", Some("New York")),
            ("London temperature now", Some("London")),
            ("weather Paris, Texas", Some("Paris Texas")),
            ("oven temperature for pizza", None),
            ("what is the weather", None),
            ("weather station with arduino and a small display", None),
            ("weather api python", None),
            ("weather station", None),
            ("cpu temperature now", None),
            ("weather Rio de Janeiro", Some("Rio de Janeiro")),
            ("rust tokio", None),
        ] {
            assert_eq!(place(query).as_deref(), expected, "{query}");
        }
    }

    #[test]
    fn a_report_has_the_numbers() {
        let places = r#"{"results":[{"name":"Londra","latitude":26.5,"longitude":83.2,"country":"India"},
            {"name":"Londra","latitude":51.5,"longitude":-0.1,"country":"Regatul Unit","admin1":"Anglia","population":8961989}]}"#;
        let found = spot(places, "londra").unwrap();
        assert_eq!((found.name.as_str(), found.latitude), ("Londra, Anglia, Regatul Unit", 51.5));
        assert_eq!(spot(places, "paris"), None);
        assert_eq!(spot("{}", "paris"), None);
        let hyphens = r#"{"results":[{"name":"Stratford-upon-Avon","latitude":52.2,"longitude":-1.7,"population":27000}]}"#;
        assert!(spot(hyphens, "stratford upon avon").is_some());
        let data = r#"{"current":{"time":"2026-12-07T06:45","temperature_2m":8.1,"apparent_temperature":5.6,"weather_code":3,"wind_speed_10m":14.2},
            "daily":{"time":["2026-12-07","2026-12-08"],"weather_code":[61,0],"temperature_2m_min":[6.1,-2.4],"temperature_2m_max":[9.8,4.0],
            "precipitation_probability_max":[80,null]}}"#;
        let url = Url::parse("https://api.open-meteo.com/v1/forecast").unwrap();
        let hit = report(data, &found, &url, false).unwrap();
        assert_eq!(hit.title, "Londra, Anglia, Regatul Unit: 8.1 °C now, overcast");
        assert_eq!(
            hit.snippet,
            "feels like 6 °C, wind 14 km/h; local time 2026-12-07 06:45. today: 6...10 °C, rain, chance of rain or snow 80%. \
             tomorrow: -2...4 °C, clear, chance of rain or snow 0%."
        );
        assert_eq!(report("{}", &found, &url, false), None);
    }
}
