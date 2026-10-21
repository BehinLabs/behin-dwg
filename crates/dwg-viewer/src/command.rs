//! The command line: the commands, their short names, and matching what is
//! typed against them (AutoCAD style: a command by its name, an alias, or
//! the start of its name).

/// One command: its name, what else it answers to, what it takes, and a line
/// of help.
pub struct Command {
    pub name: &'static str,
    pub aliases: &'static [&'static str],
    pub usage: &'static str,
    pub help: &'static str,
}

pub const COMMANDS: &[Command] = &[
    Command {
        name: "ZOOM",
        aliases: &["Z"],
        usage: "ZOOM [E | S | P | factor]",
        help: "E: extents, S: the selection, P: the previous view, a number: zoom by that factor",
    },
    Command {
        name: "EXTENTS",
        aliases: &["FIT", "ZE"],
        usage: "EXTENTS",
        help: "Zoom to the whole drawing",
    },
    Command {
        name: "VIEW",
        aliases: &["V"],
        usage: "VIEW name",
        help: "TOP, BOTTOM, FRONT, BACK, LEFT, RIGHT, SWISO, SEISO, NEISO, NWISO",
    },
    Command {
        name: "VPOINT",
        aliases: &["ORBIT", "VP"],
        usage: "VPOINT azimuth elevation",
        help: "Look from this angle, in degrees",
    },
    Command {
        name: "SELECT",
        aliases: &["SEL", "FIND"],
        usage: "SELECT text | type:LINE layer:0 color:7",
        help: "Select every object that matches (the Objects tab's find terms)",
    },
    Command {
        name: "HANDLE",
        aliases: &["HA", "GOTO"],
        usage: "HANDLE [hex ...]",
        help: "With no handle, show the selection's handles. Otherwise select the objects with these handles (hexadecimal) and zoom to them",
    },
    Command {
        name: "SELECTALL",
        aliases: &["ALL", "AI_SELALL"],
        usage: "SELECTALL",
        help: "Select every object that is drawn",
    },
    Command {
        name: "DESELECT",
        aliases: &["DES", "NONE"],
        usage: "DESELECT",
        help: "Clear the selection",
    },
    Command {
        name: "ISOLATE",
        aliases: &["ISO", "ISOLATEOBJECTS"],
        usage: "ISOLATE",
        help: "Show only the selection",
    },
    Command {
        name: "HIDE",
        aliases: &["HIDEOBJECTS"],
        usage: "HIDE",
        help: "Hide the selection",
    },
    Command {
        name: "UNISOLATE",
        aliases: &["SHOWALL", "UNHIDE", "UNISOLATEOBJECTS"],
        usage: "UNISOLATE",
        help: "Show everything again",
    },
    Command {
        name: "LAYER",
        aliases: &["LA"],
        usage: "LAYER ON|OFF|ISOLATE|ALL [name]",
        help: "Switch layers: OFF name, ON name, ISOLATE name (all others off), ALL (all on)",
    },
    Command {
        name: "LIST",
        aliases: &["LI", "PROPERTIES"],
        usage: "LIST",
        help: "Print the properties of the selected object",
    },
    Command {
        name: "DIST",
        aliases: &["MEASURE", "DI", "MEA"],
        usage: "DIST",
        help: "Measure between two clicks",
    },
    Command {
        name: "SHADE",
        aliases: &["SHADEMODE", "SHA"],
        usage: "SHADE 2D | SHADED",
        help: "Draw solids as shaded surfaces or as edges",
    },
    Command {
        name: "METAL",
        aliases: &["METALLIC"],
        usage: "METAL ON|OFF",
        help: "Metallic shading of surfaces",
    },
    Command {
        name: "THEME",
        aliases: &["BACKGROUND"],
        usage: "THEME DARK|LIGHT",
        help: "Dark or light background",
    },
    Command {
        name: "SECTION",
        aliases: &["SEC"],
        usage: "SECTION",
        help: "Open the section plane window",
    },
    Command {
        name: "LAYOUT",
        aliases: &["LAY"],
        usage: "LAYOUT [number | name]",
        help: "Go to a layout (0 is model space); with no argument, list them",
    },
    Command {
        name: "REGEN",
        aliases: &["RE", "REDRAW", "R"],
        usage: "REGEN",
        help: "Build the view again",
    },
    Command {
        name: "EXPORT",
        aliases: &["EXP", "SAVEAS", "PLOT", "PRINT"],
        usage: "EXPORT [DWG | DXF | SVG | PDF | GEOJSON | KML | KMZ | PNG]",
        help: "Open the export dialog",
    },
    Command {
        name: "OPEN",
        aliases: &["O"],
        usage: "OPEN",
        help: "Open a file",
    },
    Command {
        name: "HELP",
        aliases: &["?", "H"],
        usage: "HELP",
        help: "List the commands",
    },
    Command {
        name: "QUIT",
        aliases: &["EXIT", "Q"],
        usage: "QUIT",
        help: "Close the viewer",
    },
];

/// The command a word means: an exact name or alias first, then a name that
/// starts with it when only one does.
pub fn resolve(word: &str) -> Option<&'static Command> {
    let w = word.trim().to_ascii_uppercase();
    if w.is_empty() {
        return None;
    }
    if let Some(c) = COMMANDS
        .iter()
        .find(|c| c.name == w || c.aliases.iter().any(|a| *a == w))
    {
        return Some(c);
    }
    let mut starts = COMMANDS.iter().filter(|c| c.name.starts_with(&w));
    match (starts.next(), starts.next()) {
        (Some(c), None) => Some(c),
        _ => None,
    }
}

/// The commands whose name starts with what is typed (for the suggestions).
pub fn suggestions(prefix: &str) -> Vec<&'static Command> {
    let w = prefix.trim().to_ascii_uppercase();
    if w.is_empty() || w.contains(' ') {
        return Vec::new();
    }
    // Names that start with the text first, then those that only contain it
    // (EL suggests HELP); each group keeps the table's order.
    let mut found: Vec<(bool, &'static Command)> = COMMANDS
        .iter()
        .filter(|c| c.name.contains(&w) || c.aliases.iter().any(|a| a.contains(&w)))
        .map(|c| {
            let prefix = c.name.starts_with(&w) || c.aliases.iter().any(|a| a.starts_with(&w));
            (prefix, c)
        })
        .collect();
    found.sort_by_key(|(prefix, _)| !prefix);
    found.into_iter().map(|(_, c)| c).collect()
}

/// The command word and the rest of the line.
pub fn split(line: &str) -> (&str, &str) {
    let line = line.trim();
    match line.split_once(char::is_whitespace) {
        Some((c, rest)) => (c, rest.trim()),
        None => (line, ""),
    }
}

/// A number in the arguments (`2`, `0.5`, `2x`, `1/2`).
pub fn factor(s: &str) -> Option<f64> {
    let s = s.trim().trim_end_matches(['x', 'X']);
    if let Some((a, b)) = s.split_once('/') {
        let (a, b) = (a.trim().parse::<f64>().ok()?, b.trim().parse::<f64>().ok()?);
        return (b != 0.0)
            .then_some(a / b)
            .filter(|v| v.is_finite() && *v > 0.0);
    }
    s.parse::<f64>().ok().filter(|v| v.is_finite() && *v > 0.0)
}

/// Two angles: `120 35`, `120,35`.
pub fn angles(s: &str) -> Option<(f64, f64)> {
    let n: Vec<f64> = s
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|t| !t.is_empty())
        .filter_map(|t| t.parse().ok())
        .collect();
    match n[..] {
        [a, e] if a.is_finite() && e.is_finite() => Some((a, e)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_by_name_alias_or_unique_prefix() {
        assert_eq!(resolve("zoom").unwrap().name, "ZOOM");
        assert_eq!(resolve("z").unwrap().name, "ZOOM");
        assert_eq!(resolve("fit").unwrap().name, "EXTENTS");
        assert_eq!(resolve("isolat").unwrap().name, "ISOLATE");
        assert_eq!(resolve("vpo").unwrap().name, "VPOINT");
        // "S" starts several names and is nobody's alias.
        assert!(resolve("s").is_none());
        assert!(resolve("nonsense").is_none());
    }

    #[test]
    fn arguments() {
        assert_eq!(split("layer off  0"), ("layer", "off  0"));
        assert_eq!(split("regen"), ("regen", ""));
        assert_eq!(factor("2x"), Some(2.0));
        assert_eq!(factor("1/2"), Some(0.5));
        assert_eq!(factor("-1"), None);
        assert_eq!(angles("120,35"), Some((120.0, 35.0)));
        assert_eq!(angles("120 35"), Some((120.0, 35.0)));
        assert_eq!(angles("120"), None);
    }

    #[test]
    fn every_alias_is_unique() {
        let mut seen = std::collections::HashSet::new();
        for c in COMMANDS {
            assert!(seen.insert(c.name), "{}", c.name);
            for a in c.aliases {
                assert!(seen.insert(a), "{a}");
            }
        }
    }
}

#[cfg(test)]
mod suggestion_tests {
    use super::suggestions;

    #[test]
    fn a_substring_suggests_the_command_after_the_prefix_matches() {
        let names = |s: &str| {
            suggestions(s)
                .into_iter()
                .map(|c| c.name)
                .collect::<Vec<_>>()
        };
        assert!(names("EL").contains(&"HELP"));
        assert!(names("he").first() == Some(&"HELP"));
        assert!(names("zzz").is_empty());
    }
}
