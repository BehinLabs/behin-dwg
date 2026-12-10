//! Finding texts in the drawing: the find tool searches the plan view's
//! text shapes by their string (see `behin_dwg_render::scene::TextShape`; the
//! view's strings are already stripped of MTEXT formatting codes).

use behin_dwg_render::scene::Shape;

use crate::Drawing;

/// A text of the drawing as the find tool lists it.
#[derive(Debug, Clone, uniffi::Record)]
pub struct TextInfo {
    /// The top-level entity the text belongs to (a block's texts name the
    /// INSERT).
    pub handle: u64,
    /// The string as drawn.
    pub text: String,
    pub layer: String,
}

#[uniffi::export]
impl Drawing {
    /// The texts of `layout`'s plan view whose string contains `query`
    /// (case-insensitive), at most `limit`, in drawing order.
    pub fn search_texts(&self, layout: u32, query: String, limit: u32) -> Vec<TextInfo> {
        let q = query.trim().to_lowercase();
        if q.is_empty() || limit == 0 {
            return Vec::new();
        }
        let Ok(g) = self.view(layout) else {
            return Vec::new();
        };
        let mut out: Vec<TextInfo> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for prim in &g.prims {
            if !self.layer_shown(prim.layer) {
                continue;
            }
            let Shape::Text(t) = &prim.shape else {
                continue;
            };
            if !t.text.to_lowercase().contains(&q) || !seen.insert(prim.entity) {
                continue;
            }
            let layer = self
                .doc
                .layers
                .get(prim.layer as usize)
                .map_or(String::new(), |l| l.name.clone());
            out.push(TextInfo {
                handle: prim.entity,
                text: t.text.clone(),
                layer,
            });
            if out.len() >= limit as usize {
                break;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn search_finds_a_text_and_names_its_layer() {
        let d = crate::tests::cube_with(
            "0\nTEXT\n5\n400\n8\n0\n10\n10\n20\n20\n40\n2.0\n1\nHello Pit\n",
        );
        assert!(d.search_texts(0, "zzz".into(), 10).is_empty());
        assert!(d.search_texts(0, "".into(), 10).is_empty());
        assert!(d.search_texts(0, "hello".into(), 0).is_empty());
        let hits = d.search_texts(0, "pit".into(), 10);
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert_eq!(hits[0].text, "Hello Pit");
        // The bare fixture has no LAYER table: the reader creates the layer the
        // text is on (as AutoCAD does), so it is named.
        assert_eq!(hits[0].layer, "0");
        // The whole string reads too.
        assert_eq!(d.search_texts(0, "hello pit".into(), 10).len(), 1);
    }
}
