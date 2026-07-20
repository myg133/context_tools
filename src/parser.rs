//! YAML loading and basic validation for `Design` files.

use std::path::Path;

use anyhow::{Context, Result};

use crate::types::Design;

/// Load a design from a YAML file.
///
/// Wraps both the file read and the YAML deserialization with
/// `anyhow::Context` so error messages point at the offending path.
pub fn load_design(path: &Path) -> Result<Design> {
    let content = std::fs::read_to_string(path)
        .with_context(|| format!("reading design file: {}", path.display()))?;
    let design: Design = serde_yml::from_str(&content)
        .with_context(|| format!("parsing YAML in: {}", path.display()))?;
    validate(&design).with_context(|| format!("validating design: {}", path.display()))?;
    Ok(design)
}

/// Structural checks that go beyond what serde can express:
/// - At least one slot.
/// - Slot ids are unique.
/// - `http-api` slots reference writing tools that exist in a `tools` slot.
/// - Exactly one `user` slot.
///
/// More semantic checks (budget totals, position references) come
/// once the assembler lands.
pub fn validate(design: &Design) -> Result<()> {
    if design.slots.is_empty() {
        anyhow::bail!("design must define at least one slot");
    }

    let mut seen_ids = std::collections::HashSet::new();
    for slot in &design.slots {
        if !seen_ids.insert(&slot.id) {
            anyhow::bail!("duplicate slot id: {}", slot.id);
        }
    }

    let tool_names: std::collections::HashSet<&str> = design
        .slots
        .iter()
        .filter(|s| s.kind == crate::types::SlotKind::Tools)
        .flat_map(|s| s.tools.iter().map(|t| t.name.as_str()))
        .collect();

    for slot in &design.slots {
        if slot.kind == crate::types::SlotKind::HttpApi {
            for writer in &slot.writing_tools {
                if !tool_names.contains(writer.as_str()) {
                    anyhow::bail!(
                        "http-api slot '{}' references unknown writing tool: '{}'",
                        slot.id,
                        writer
                    );
                }
            }
        }
    }

    let user_count = design
        .slots
        .iter()
        .filter(|s| s.kind == crate::types::SlotKind::User)
        .count();
    if user_count != 1 {
        anyhow::bail!(
            "design must have exactly one 'user' slot, found {}",
            user_count
        );
    }

    Ok(())
}