//! The colour of a material whose diffuse map is a texture file. The DWG keeps
//! only the path (`Category.Subcategory.Name.jpg`, from the AutoCAD texture
//! library), not the image, and the diffuse colour is usually a grey default.
//! The texture's family, read from the path's category words, gives the colour
//! that the drawing's own preview shows.

/// The colour of a texture from its path, or None when no word of the path
/// names a family we know (the material then keeps its diffuse colour).
pub fn colour(path: &str) -> Option<u32> {
    let file = path.rsplit(['\\', '/']).next().unwrap_or(path);
    let words: Vec<String> = file
        .split(|c: char| !c.is_ascii_alphabetic())
        .filter(|w| !w.is_empty())
        .map(|w| w.to_ascii_lowercase())
        .collect();
    // Families in order: the first one with a word that matches wins, so a
    // species of wood is wood before anything else in its name is read.
    const FAMILIES: &[(&[&str], u32)] = &[
        (
            &[
                "wood", "woods", "oak", "pine", "mahogany", "birch", "beech", "walnut", "cherry",
                "spruce", "ash", "elm", "bocote", "goncalo", "andiroba", "maple",
            ],
            0x9A6B3E,
        ),
        (
            &["tile", "terrazzo", "brick", "terracotta", "clay"],
            0xB0704F,
        ),
        (&["carpet", "berber", "rug"], 0x9C9184),
        (
            &[
                "paint",
                "painting",
                "painted",
                "plaster",
                "stucco",
                "wallcovering",
                "covering",
            ],
            0xE4DCC6,
        ),
        (
            &[
                "marble",
                "granite",
                "limestone",
                "stone",
                "masonry",
                "travertine",
                "slate",
            ],
            0xC4BEB2,
        ),
        (&["concrete", "cement", "mortar"], 0x9A9A9A),
        (
            &[
                "grass",
                "hedge",
                "bluegrass",
                "bermuda",
                "turf",
                "foliage",
                "leaf",
                "leaves",
            ],
            0x5E8A4A,
        ),
        (&["gravel", "pebble", "sand"], 0xA69D8E),
        (&["asphalt", "paving", "road"], 0x5A5A5E),
        (&["shingle", "shingles", "roofing", "roof"], 0x6E6A68),
        (
            &[
                "metal",
                "alloy",
                "steel",
                "chrome",
                "aluminum",
                "aluminium",
                "brass",
                "copper",
                "iron",
            ],
            0xA9AEB3,
        ),
        (&["glass", "glazing", "mirror"], 0xB7D3DC),
        (
            &[
                "fabric",
                "fabrics",
                "textile",
                "stripes",
                "pattern",
                "upholstery",
                "leather",
            ],
            0x9C8F82,
        ),
        (&["plastic", "plastics", "vinyl", "rubber"], 0xB8B2AA),
    ];
    FAMILIES
        .iter()
        .find(|(names, _)| words.iter().any(|w| names.contains(&w.as_str())))
        .map(|&(_, rgb)| rgb)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The texture families of the estudio drawing (AutoCAD 2008 library, the
    /// backslashes of a Windows path): wood, tile, carpet, paint and wood again.
    #[test]
    fn the_library_paths_of_a_drawing_map_to_their_families() {
        let wood =
            colour(r"C:\AU2008\Textures\Woods - Plastics.Finish Carpentry.Wood.Red Birch.jpg");
        assert_eq!(wood, Some(0x9A6B3E));
        let tile = colour(r"C:\AU2008\Textures\Finishes.Flooring.Tile.Square.Brown.jpg");
        assert_eq!(tile, Some(0xB0704F));
        let carpet = colour(r"C:\AU2008\Textures\Finishes.Flooring.Carpet.Berber.Pattern.1.jpg");
        assert_eq!(carpet, Some(0x9C9184));
        let paint = colour(r"C:\AU2008\Textures\Finishes.Painting.Paint.Fireproofing.jpg");
        assert_eq!(paint, Some(0xE4DCC6));
    }

    /// The same taxonomy holds in the other texture libraries of the corpus:
    /// the category is the first word that names a family, wherever it sits.
    #[test]
    fn the_family_is_read_from_any_library_layout() {
        assert_eq!(
            colour(
                "C:/Program Files (x86)/Autodesk Shared/Materials/Textures/1/Mats/Masonry.Stone.Granite.Square.Copper-Black-Blue.png"
            ),
            Some(0xC4BEB2)
        );
        assert_eq!(colour("Sitework.Planting.Grass.Thick.png"), Some(0x5E8A4A));
        // "Planting" is the library's category for ground covers of all kinds:
        // a sand or gravel under it is sand or gravel, not grass.
        assert_eq!(colour("Sitework.Planting.Sand.png"), Some(0xA69D8E));
        assert_eq!(colour("Sitework.Planting.Gravel.Mixed.png"), Some(0xA69D8E));
        assert_eq!(
            colour("Finishes.Gypsum Board.Painted.White.jpg"),
            Some(0xE4DCC6)
        );
        assert_eq!(
            colour("Concrete.Cast-In-Place.SandBlasted.Bump.jpg"),
            Some(0x9A9A9A)
        );
        // The bump map of a wood is wood too, and a species name is enough.
        assert_eq!(
            colour("Woods&Plastics.FinishCarpentry.Wood.Andiroba.Bump.jpg"),
            Some(0x9A6B3E)
        );
    }

    /// A file of an unknown family (a photo, a flag) keeps the diffuse colour.
    #[test]
    fn an_unknown_texture_has_no_colour() {
        assert_eq!(
            colour(r"D:\UAE\clases autocad\Libreria3d\transbordador\nasa.jpg"),
            None
        );
        assert_eq!(colour("E:/George/IMAGENES/gye004[1].jpg"), None);
    }
}
