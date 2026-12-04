use ac_protocol::model::ContentBlock;
use serde_json::{Map, json};

use super::request::{output_schema, parse_title};
use super::*;
use crate::wire::client::Model;

fn model(id: &str, hidden: bool, default: bool, efforts: &[&str]) -> Model {
    serde_json::from_value(json!({
        "id": id, "model": id, "hidden": hidden, "isDefault": default,
        "supportedReasoningEfforts": efforts.iter()
            .map(|e| json!({"reasoningEffort": e, "description": ""}))
            .collect::<Vec<_>>()
    }))
    .unwrap()
}

fn catalog() -> Vec<Model> {
    vec![
        model("big", false, true, &["medium", "high", "low"]),
        model("small", false, false, &["high", "minimal", "low"]),
        model("secret", true, false, &["low"]),
        model("odd", false, false, &["turbo", "warp"]),
    ]
}

fn prices(table: &'static [(&'static str, f64)]) -> TitlePrices {
    TitlePrices::new(move |id| table.iter().find(|(k, _)| *k == id).map(|(_, p)| *p))
}

fn pick(m: Option<&str>, e: Option<&str>) -> TitleChoice {
    TitleChoice {
        model: m.map(str::to_owned),
        effort: e.map(str::to_owned),
    }
}

#[test]
fn the_lowest_effort_follows_codex_s_scale() {
    let c = catalog();
    assert_eq!(lowest_effort(&c[0]).as_deref(), Some("low"));
    assert_eq!(lowest_effort(&c[1]).as_deref(), Some("minimal"));
    // Efforts Codex does not name: the first listed.
    assert_eq!(lowest_effort(&c[3]).as_deref(), Some("turbo"));
    assert_eq!(lowest_effort(&model("none", false, false, &[])), None);
}

#[test]
fn title_model_wins() {
    let c = catalog();
    let p = prices(&[("small", 0.1)]);
    assert_eq!(
        choose(&c, Some("big"), None, Some(&p)),
        pick(Some("big"), Some("low"))
    );
    // A model the list does not know: no effort is sent.
    assert_eq!(
        choose(&c, Some("elsewhere"), None, Some(&p)),
        pick(Some("elsewhere"), None)
    );
}

#[test]
fn the_cheapest_listed_model_is_chosen() {
    let c = catalog();
    // The hidden model is cheaper but not offered.
    let p = prices(&[("big", 5.0), ("small", 0.5), ("secret", 0.01)]);
    assert_eq!(
        choose(&c, None, Some("big"), Some(&p)),
        pick(Some("small"), Some("minimal"))
    );
    // Equal prices: the first listed.
    let p = prices(&[("big", 1.0), ("small", 1.0)]);
    assert_eq!(
        choose(&c, None, None, Some(&p)).model.as_deref(),
        Some("big")
    );
    // NaN and negative prices are not prices.
    let p = prices(&[("small", f64::NAN), ("odd", -1.0), ("big", 3.0)]);
    assert_eq!(
        choose(&c, None, None, Some(&p)).model.as_deref(),
        Some("big")
    );
}

#[test]
fn without_prices_the_session_s_model_makes_the_title() {
    let c = catalog();
    let none = prices(&[]);
    assert_eq!(
        choose(&c, None, Some("small"), Some(&none)),
        pick(Some("small"), Some("minimal"))
    );
    assert_eq!(
        choose(&c, None, Some("small"), None),
        pick(Some("small"), Some("minimal"))
    );
    // No session model: Codex's default.
    assert_eq!(choose(&c, None, None, None), pick(Some("big"), Some("low")));
    assert_eq!(choose(&[], None, None, None), TitleChoice::default());
}

#[test]
fn only_typed_text_is_sent_and_it_is_cut() {
    let input = vec![
        ContentBlock::text("  Fix the flaky retry test  "),
        serde_json::from_value(json!({"type": "file", "path": "/w/src/retry.rs"})).unwrap(),
        ContentBlock::text(""),
        ContentBlock::text("in ac-store"),
    ];
    assert_eq!(
        prompt_text(&input).as_deref(),
        Some("Fix the flaky retry test\n\nin ac-store")
    );
    assert_eq!(prompt_text(&[]), None);
    assert_eq!(prompt_text(&[ContentBlock::text("   ")]), None);
    let long = "é".repeat(PROMPT_LIMIT + 10);
    let cut = prompt_text(&[ContentBlock::text(long)]).unwrap();
    assert_eq!(cut.chars().count(), PROMPT_LIMIT);
}

#[test]
fn the_answer_is_parsed() {
    assert_eq!(
        parse_title(" {\"title\": \" Fix the retry test \"} ").as_deref(),
        Some("Fix the retry test")
    );
    assert_eq!(parse_title("{\"title\": \"  \"}"), None);
    assert_eq!(parse_title("{\"name\": \"x\"}"), None);
    assert_eq!(parse_title("Fix the retry test"), None);
    assert_eq!(parse_title("{\"title\": 3}"), None);
    assert_eq!(output_schema()["required"], json!(["title"]));
}

#[test]
fn a_request_is_due_once_on_the_first_turn() {
    let s = crate::config::Settings::from_map(&Map::new());
    let input = vec![ContentBlock::text("hello")];
    let mut t = Titling::new(true, &s, "/w".into(), None, Running::default());
    assert_eq!(t.first_turn(&input).as_deref(), Some("hello"));
    assert_eq!(t.first_turn(&input), None);
    // A first turn without text uses up the chance.
    let mut t = Titling::new(true, &s, "/w".into(), None, Running::default());
    assert_eq!(t.first_turn(&[]), None);
    assert_eq!(t.first_turn(&input), None);
    // Resumed or given a title: never.
    let mut t = Titling::new(false, &s, "/w".into(), None, Running::default());
    assert_eq!(t.first_turn(&input), None);
    // `titles = false`: never, but Codex's name is still eligible.
    let off = json!({"titles": false});
    let s = crate::config::Settings::from_map(off.as_object().unwrap());
    let mut t = Titling::new(true, &s, "/w".into(), None, Running::default());
    assert!(t.eligible);
    assert_eq!(t.first_turn(&input), None);
}
