//! Keeping only some entities of a DXF tag stream (export of a selection).

use super::tags::{Tag, Value};
use std::collections::HashSet;

/// `tags` with the model-space entities replaced by the entities whose handle
/// is in `handles`, wherever they are (in `ENTITIES` or inside a block
/// definition; those from a block are moved to model space). Blocks, tables
/// and the rest stay, so an INSERT keeps its definition. A POLYLINE or INSERT
/// takes its VERTEX / ATTRIB … SEQEND group with it.
pub fn keep_entities(tags: &[Tag], handles: &HashSet<u64>) -> Vec<Tag> {
    // Start index of every group (a tag with code 0).
    let starts: Vec<usize> = (0..tags.len()).filter(|&i| tags[i].code == 0).collect();
    let group_end = |g: usize| starts.get(g + 1).copied().unwrap_or(tags.len());
    let name = |g: usize| tags[starts[g]].value.as_str().unwrap_or("");
    let handle_of = |g: usize| {
        tags[starts[g]..group_end(g)]
            .iter()
            .find(|t| t.code == 5)
            .and_then(|t| match &t.value {
                Value::Handle(h) => Some(*h),
                Value::Str(s) => u64::from_str_radix(s.trim(), 16).ok(),
                _ => None,
            })
    };
    let mut section = String::new();
    let mut kept: Vec<Tag> = Vec::new();
    let mut entities: Option<(usize, usize)> = None; // tag range of the ENTITIES section's content
    let mut g = 0;
    while g < starts.len() {
        match name(g) {
            "SECTION" => {
                let end = group_end(g);
                section = tags[starts[g]..end]
                    .iter()
                    .find(|t| t.code == 2)
                    .and_then(|t| t.value.as_str())
                    .unwrap_or("")
                    .to_string();
                if section == "ENTITIES" {
                    entities = Some((end, end));
                }
                g += 1;
            }
            "ENDSEC" => {
                if section == "ENTITIES"
                    && let Some(e) = &mut entities
                {
                    e.1 = starts[g];
                }
                section.clear();
                g += 1;
            }
            n if section == "ENTITIES"
                || (section == "BLOCKS" && n != "BLOCK" && n != "ENDBLK") =>
            {
                // One entity, with its sub-entities up to SEQEND.
                let first = g;
                let compound = matches!(n, "POLYLINE" | "INSERT");
                g += 1;
                if compound {
                    let mut k = g;
                    while k < starts.len() && matches!(name(k), "VERTEX" | "ATTRIB") {
                        k += 1;
                    }
                    if k < starts.len() && name(k) == "SEQEND" {
                        g = k + 1;
                    }
                }
                if handle_of(first).is_some_and(|h| handles.contains(&h)) {
                    let from_block = section == "BLOCKS";
                    // A copy taken out of a block gets a handle of its own.
                    kept.extend(
                        tags[starts[first]..group_end(g - 1)]
                            .iter()
                            .filter(|t| !(from_block && (t.code == 5 || t.code == 330)))
                            .cloned(),
                    );
                }
            }
            _ => g += 1,
        }
    }
    let Some((a, b)) = entities else {
        return tags.to_vec();
    };
    let mut out = Vec::with_capacity(tags.len() / 4);
    out.extend_from_slice(&tags[..a]);
    out.extend(kept);
    out.extend_from_slice(&tags[b..]);
    out
}
