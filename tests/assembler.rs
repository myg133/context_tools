//! Integration tests for the assembler.
//!
//! These exercise the pure-logic pipeline (ordering, strategy,
//! token estimation) end-to-end without touching any I/O or LLM.

use std::collections::HashMap;

use context_tools::assembler::{assemble, CharEstimator};
use context_tools::trace::{SlotSource, Turn};
use context_tools::types::{Design, Position, Slot, SlotKind, Strategy};

fn slot(id: &str, kind: SlotKind, budget: usize, position: Position, strategy: Option<Strategy>, content: Option<&str>) -> Slot {
    Slot {
        id: id.to_string(),
        kind,
        budget,
        strategy,
        position,
        tools: vec![],
        content: content.map(|s| s.to_string()),
        writing_tools: vec![],
        timeout: None,
        retry: None,
    }
}

fn design(slots: Vec<Slot>) -> Design {
    Design {
        name: "test".to_string(),
        model: "test-model".to_string(),
        context_window: 100_000,
        slots,
    }
}

fn empty_outputs() -> HashMap<String, String> {
    HashMap::new()
}

#[test]
fn slots_are_ordered_anchor_then_middle_then_last() {
    // Anchor first, then After/Dynamic, then Last — regardless of array order.
    let slots = vec![
        slot("u", SlotKind::User, 100, Position::Last, None, None),
        slot("m", SlotKind::Skills, 100, Position::After, None, None),
        slot("a", SlotKind::Rules, 100, Position::Anchor, None, Some("A")),
    ];
    let d = design(slots);
    let t = assemble(&d, &[], "hi", &empty_outputs(), &CharEstimator);
    let ids: Vec<&str> = t.slots.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, vec!["a", "m", "u"]);
}

#[test]
fn user_input_lands_in_user_slot() {
    let slots = vec![
        slot("sys", SlotKind::Rules, 100, Position::Anchor, None, Some("system")),
        slot("u", SlotKind::User, 100, Position::Last, None, None),
    ];
    let t = assemble(&design(slots), &[], "上海天气", &empty_outputs(), &CharEstimator);
    let user = t.slots.iter().find(|s| s.id == "u").unwrap();
    assert_eq!(user.content, "上海天气");
    assert!(matches!(user.source, SlotSource::UserInput));
    assert!(user.token_estimate > 0);
}

#[test]
fn history_rolling_drops_older_turns() {
    let slots = vec![slot(
        "h",
        SlotKind::History,
        100_000,
        Position::Dynamic,
        Some(Strategy::Rolling { n: 2 }),
        None,
    )];
    let history = vec![
        Turn { user: "u1".into(), assistant: "a1".into() },
        Turn { user: "u2".into(), assistant: "a2".into() },
        Turn { user: "u3".into(), assistant: "a3".into() },
        Turn { user: "u4".into(), assistant: "a4".into() },
    ];
    let t = assemble(&design(slots), &history, "u5", &empty_outputs(), &CharEstimator);
    let h = &t.slots[0];

    match h.source {
        SlotSource::History { turn_count } => assert_eq!(turn_count, 2),
        _ => panic!("expected history source"),
    }
    assert!(h.content.contains("u3"));
    assert!(h.content.contains("u4"));
    assert!(!h.content.contains("u1"));
    assert!(!h.content.contains("u2"));
    assert!(h.notes.iter().any(|n| n.contains("rolling dropped 2 older turn(s)")));
}

#[test]
fn fixed_strategy_truncates_when_exceeding_elastic() {
    // Budget 100 with elasticity 5 → max 105 tokens.
    // Content is ~600 chars → ~200 tokens, well over the elastic ceiling.
    let long = "x".repeat(600);
    let slots = vec![slot(
        "s",
        SlotKind::Rules,
        100,
        Position::Anchor,
        Some(Strategy::Fixed { elasticity: 5 }),
        Some(&long),
    )];
    let t = assemble(&design(slots), &[], "hi", &empty_outputs(), &CharEstimator);
    let s = &t.slots[0];
    assert!(s.token_estimate <= 105, "got {}", s.token_estimate);
    assert!(s.content.ends_with("..."));
    assert_eq!(s.strategy_applied.as_deref(), Some("fixed ±5%"));
    assert!(t.warnings.iter().any(|w| w.contains("'s' over budget")));
}

#[test]
fn fixed_strategy_keeps_within_elastic_without_truncation() {
    // Budget 100 with elasticity 50 → max 150 tokens.
    // Content is ~360 chars → ~120 tokens (over budget 100, within elastic 150).
    let moderate = "x".repeat(360);
    let slots = vec![slot(
        "s",
        SlotKind::Rules,
        100,
        Position::Anchor,
        Some(Strategy::Fixed { elasticity: 50 }),
        Some(&moderate),
    )];
    let t = assemble(&design(slots), &[], "hi", &empty_outputs(), &CharEstimator);
    let s = &t.slots[0];
    assert_eq!(s.content.len(), moderate.len(), "should not truncate within elastic");
    assert!(s.notes.iter().any(|n| n.contains("within elastic")));
    assert_eq!(s.strategy_applied.as_deref(), Some("fixed ±50%"));
}

#[test]
fn http_api_concatenates_writing_tools_in_order() {
    let mut live = slot("live", SlotKind::HttpApi, 1000, Position::After, None, None);
    live.writing_tools = vec!["a".into(), "b".into()];

    let slots = vec![
        slot("sys", SlotKind::Rules, 100, Position::Anchor, None, Some("s")),
        live,
    ];

    let mut outputs = HashMap::new();
    outputs.insert("a".into(), "ALPHA".into());
    outputs.insert("b".into(), "BETA".into());

    let t = assemble(&design(slots), &[], "hi", &outputs, &CharEstimator);
    let live = t.slots.iter().find(|s| s.id == "live").unwrap();

    // a appears before b in the concatenated content
    let a_pos = live.content.find("ALPHA").unwrap();
    let b_pos = live.content.find("BETA").unwrap();
    assert!(a_pos < b_pos);

    // source tags the first writing tool
    match &live.source {
        SlotSource::ToolOutput { tool_name } => assert_eq!(tool_name, "a"),
        _ => panic!("expected tool_output source"),
    }

    // no "waiting" note since both tools produced output
    assert!(!live.notes.iter().any(|n| n.contains("waiting")));
}

#[test]
fn http_api_notes_unfilled_writers() {
    let mut live = slot("live", SlotKind::HttpApi, 1000, Position::After, None, None);
    live.writing_tools = vec!["present".into(), "missing".into()];

    let slots = vec![
        slot("sys", SlotKind::Rules, 100, Position::Anchor, None, Some("s")),
        live,
    ];
    let mut outputs = HashMap::new();
    outputs.insert("present".into(), "X".into());

    let t = assemble(&design(slots), &[], "hi", &outputs, &CharEstimator);
    let live = t.slots.iter().find(|s| s.id == "live").unwrap();
    assert!(live.notes.iter().any(|n| n.contains("waiting on 1 tool")));
}

#[test]
fn utilization_is_total_over_context_window() {
    let slots = vec![slot(
        "s",
        SlotKind::Rules,
        100,
        Position::Anchor,
        None,
        Some(&"x".repeat(300)), // 100 tokens
    )];
    let mut d = design(slots);
    d.context_window = 1000;
    let t = assemble(&d, &[], "hi", &empty_outputs(), &CharEstimator);
    assert!((t.utilization - 0.1).abs() < 1e-5);
    assert_eq!(t.total_tokens, 100);
}

#[test]
fn summary_strategy_is_a_stub_for_now() {
    let slots = vec![slot(
        "h",
        SlotKind::History,
        100_000,
        Position::Dynamic,
        Some(Strategy::Summary),
        None,
    )];
    let history = vec![
        Turn { user: "u1".into(), assistant: "a1".into() },
        Turn { user: "u2".into(), assistant: "a2".into() },
    ];
    let t = assemble(&design(slots), &history, "u3", &empty_outputs(), &CharEstimator);
    let h = &t.slots[0];
    assert!(h.notes.iter().any(|n| n.contains("summary strategy stub")));
    // Both turns kept (no real compression yet)
    match h.source {
        SlotSource::History { turn_count } => assert_eq!(turn_count, 2),
        _ => panic!("expected history source"),
    }
}

#[test]
fn position_index_matches_assembly_order() {
    let slots = vec![
        slot("a", SlotKind::Rules, 100, Position::Anchor, None, Some("A")),
        slot("b", SlotKind::Skills, 100, Position::After, None, Some("B")),
        slot("c", SlotKind::User, 100, Position::Last, None, None),
    ];
    let t = assemble(&design(slots), &[], "USER", &empty_outputs(), &CharEstimator);
    assert_eq!(t.slots[0].position_index, 0);
    assert_eq!(t.slots[0].id, "a");
    assert_eq!(t.slots[1].position_index, 1);
    assert_eq!(t.slots[2].position_index, 2);
}

#[test]
fn turn_number_is_history_length_plus_one() {
    let slots = vec![slot("u", SlotKind::User, 100, Position::Last, None, None)];
    let history = vec![
        Turn { user: "u1".into(), assistant: "a1".into() },
        Turn { user: "u2".into(), assistant: "a2".into() },
    ];
    let t = assemble(&design(slots), &history, "u3", &empty_outputs(), &CharEstimator);
    assert_eq!(t.turn_number, 3);
}