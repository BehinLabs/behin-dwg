//! The header-variable table, transcribed in order from spec §9.
//!
//! Names are the DXF `$` names without the `$` where one exists. Paper-space
//! duplicates use the DXF `P…` names. Undocumented values are named `UNKNOWN_n`.
//! A name may appear more than once, but only in disjoint version ranges.

use crate::version::Version;

/// Value type of a header variable, named after the spec's bit-code types (§2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ty {
    /// Single bit.
    B,
    /// Bit short (16-bit).
    BS,
    /// Bit long (32-bit).
    BL,
    /// Bit long long (64-bit).
    BLL,
    /// Bit double.
    BD,
    /// Raw char (one byte).
    RC,
    /// 2D point of raw doubles (`2RD`).
    Rd2,
    /// 3D point of bit doubles (`3BD`).
    Bd3,
    /// `TV`, or `T` (identical before R2007, where the spec writes `T`).
    TV,
    /// Handle in the handle stream.
    H,
    /// Handle that stays in the data stream (`HANDSEED`).
    HData,
    /// Color (`CMC`).
    CMC,
}

/// Whether a header variable is present.
#[derive(Debug, Clone, Copy)]
pub enum Cond {
    /// Present in every file whose version is in range.
    Always,
    /// Present only when the named `BS` variable has this value.
    IfEq(&'static str, i16),
}

/// One entry of the header-variable table: what is stored, and for which versions.
#[derive(Debug, Clone, Copy)]
pub struct Var {
    /// DXF `$` name without the `$` (or `UNKNOWN_n`).
    pub name: &'static str,
    /// How the value is encoded.
    pub ty: Ty,
    /// First version that stores the variable.
    pub min: Version,
    /// Last version that stores the variable.
    pub max: Version,
    /// Extra presence condition besides the version range.
    pub cond: Cond,
}

impl Var {
    /// Whether the variable is stored in version `v` (`min <= v <= max`; the condition in `cond` is not evaluated).
    pub fn present_in(&self, v: Version) -> bool {
        self.min <= v && v <= self.max
    }
}

/// Build a `&[Var]` table: `[min, max] TYPE "NAME", … ;` groups.
#[macro_export]
#[doc(hidden)]
macro_rules! vars {
    ($( [$min:ident, $max:ident] $( $ty:ident $name:literal $(if $cn:literal == $cv:literal)? ),+ ;)+) => {
        &[ $( $( $crate::sections::header_vars::Var {
            name: $name,
            ty: $crate::sections::header_vars::Ty::$ty,
            min: $crate::version::Version::$min,
            max: $crate::version::Version::$max,
            cond: $crate::vars!(@cond $($cn, $cv)?),
        }, )+ )+ ]
    };
    (@cond) => { $crate::sections::header_vars::Cond::Always };
    (@cond $n:literal, $v:literal) => { $crate::sections::header_vars::Cond::IfEq($n, $v) };
}

/// The header variables in file order.
pub static VARS: &[Var] = crate::vars! {
    [R2013, R2018] BLL "REQUIREDVERSIONS";
    [R13, R2018]
        BD "UNKNOWN_UNIT1_RATIO", BD "UNKNOWN_UNIT2_RATIO", BD "UNKNOWN_UNIT3_RATIO",
        BD "UNKNOWN_UNIT4_RATIO", TV "UNKNOWN_UNIT1_NAME", TV "UNKNOWN_UNIT2_NAME",
        TV "UNKNOWN_UNIT3_NAME", TV "UNKNOWN_UNIT4_NAME", BL "UNKNOWN_8", BL "UNKNOWN_9";
    [R13, R14] BS "UNKNOWN_10";
    [R13, R2000] H "VX_TABLE_RECORD";
    [R13, R2018] B "DIMASO", B "DIMSHO";
    [R13, R14] B "DIMSAV";
    [R13, R2018]
        B "PLINEGEN", B "ORTHOMODE", B "REGENMODE", B "FILLMODE", B "QTEXTMODE",
        B "PSLTSCALE", B "LIMCHECK";
    [R13, R14] B "BLIPMODE";
    [R2004, R2018] B "UNKNOWN_11";
    [R13, R2018] B "USRTIMER", B "SKPOLY", B "ANGDIR", B "SPLFRAME";
    [R13, R14] B "ATTREQ", B "ATTDIA";
    [R13, R2018] B "MIRRTEXT", B "WORLDVIEW";
    [R13, R14] B "WIREFRAME";
    [R13, R2018] B "TILEMODE", B "PLIMCHECK", B "VISRETAIN";
    [R13, R14] B "DELOBJ";
    [R13, R2018] B "DISPSILH", B "PELLIPSE", BS "PROXYGRAPHICS";
    [R13, R14] BS "DRAGMODE";
    [R13, R2018] BS "TREEDEPTH", BS "LUNITS", BS "LUPREC", BS "AUNITS", BS "AUPREC";
    [R13, R14] BS "OSMODE";
    [R13, R2018] BS "ATTMODE";
    [R13, R14] BS "COORDS";
    [R13, R2018] BS "PDMODE";
    [R13, R14] BS "PICKSTYLE";
    [R2004, R2018] BL "UNKNOWN_12", BL "UNKNOWN_13", BL "UNKNOWN_14";
    [R13, R2018]
        BS "USERI1", BS "USERI2", BS "USERI3", BS "USERI4", BS "USERI5", BS "SPLINESEGS",
        BS "SURFU", BS "SURFV", BS "SURFTYPE", BS "SURFTAB1", BS "SURFTAB2", BS "SPLINETYPE",
        BS "SHADEDGE", BS "SHADEDIF", BS "UNITMODE", BS "MAXACTVP", BS "ISOLINES",
        BS "CMLJUST", BS "TEXTQLTY",
        BD "LTSCALE", BD "TEXTSIZE", BD "TRACEWID", BD "SKETCHINC", BD "FILLETRAD",
        BD "THICKNESS", BD "ANGBASE", BD "PDSIZE", BD "PLINEWID", BD "USERR1", BD "USERR2",
        BD "USERR3", BD "USERR4", BD "USERR5", BD "CHAMFERA", BD "CHAMFERB", BD "CHAMFERC",
        BD "CHAMFERD", BD "FACETRES", BD "CMLSCALE", BD "CELTSCALE";
    [R13, R2018] TV "MENUNAME";
    [R13, R2018]
        BL "TDCREATE_DAY", BL "TDCREATE_MS", BL "TDUPDATE_DAY", BL "TDUPDATE_MS";
    [R2004, R2018] BL "UNKNOWN_15", BL "UNKNOWN_16", BL "UNKNOWN_17";
    [R13, R2018]
        BL "TDINDWG_DAYS", BL "TDINDWG_MS", BL "TDUSRTIMER_DAYS", BL "TDUSRTIMER_MS",
        CMC "CECOLOR", HData "HANDSEED", H "CLAYER", H "TEXTSTYLE", H "CELTYPE";
    [R2007, R2018] H "CMATERIAL";
    [R13, R2018] H "DIMSTYLE", H "CMLSTYLE";
    [R2000, R2018] BD "PSVPSCALE";
    [R13, R2018]
        Bd3 "PINSBASE", Bd3 "PEXTMIN", Bd3 "PEXTMAX", Rd2 "PLIMMIN", Rd2 "PLIMMAX",
        BD "PELEVATION", Bd3 "PUCSORG", Bd3 "PUCSXDIR", Bd3 "PUCSYDIR", H "PUCSNAME";
    [R2000, R2018]
        H "PUCSORTHOREF", BS "PUCSORTHOVIEW", H "PUCSBASE", Bd3 "PUCSORGTOP",
        Bd3 "PUCSORGBOTTOM", Bd3 "PUCSORGLEFT", Bd3 "PUCSORGRIGHT", Bd3 "PUCSORGFRONT",
        Bd3 "PUCSORGBACK";
    [R13, R2018]
        Bd3 "INSBASE", Bd3 "EXTMIN", Bd3 "EXTMAX", Rd2 "LIMMIN", Rd2 "LIMMAX",
        BD "ELEVATION", Bd3 "UCSORG", Bd3 "UCSXDIR", Bd3 "UCSYDIR", H "UCSNAME";
    [R2000, R2018]
        H "UCSORTHOREF", BS "UCSORTHOVIEW", H "UCSBASE", Bd3 "UCSORGTOP", Bd3 "UCSORGBOTTOM",
        Bd3 "UCSORGLEFT", Bd3 "UCSORGRIGHT", Bd3 "UCSORGFRONT", Bd3 "UCSORGBACK",
        TV "DIMPOST", TV "DIMAPOST";
    [R13, R14]
        B "DIMTOL", B "DIMLIM", B "DIMTIH", B "DIMTOH", B "DIMSE1", B "DIMSE2", B "DIMALT",
        B "DIMTOFL", B "DIMSAH", B "DIMTIX", B "DIMSOXD", RC "DIMALTD", RC "DIMZIN",
        B "DIMSD1", B "DIMSD2", RC "DIMTOLJ", RC "DIMJUST", RC "DIMFIT", B "DIMUPT",
        RC "DIMTZIN", RC "DIMALTZ", RC "DIMALTTZ", RC "DIMTAD", BS "DIMUNIT", BS "DIMAUNIT",
        BS "DIMDEC", BS "DIMTDEC", BS "DIMALTU", BS "DIMALTTD", H "DIMTXSTY";
    [R13, R2018]
        BD "DIMSCALE", BD "DIMASZ", BD "DIMEXO", BD "DIMDLI", BD "DIMEXE", BD "DIMRND",
        BD "DIMDLE", BD "DIMTP", BD "DIMTM";
    [R2007, R2018] BD "DIMFXL", BD "DIMJOGANG", BS "DIMTFILL", CMC "DIMTFILLCLR";
    [R2000, R2018]
        B "DIMTOL", B "DIMLIM", B "DIMTIH", B "DIMTOH", B "DIMSE1", B "DIMSE2", BS "DIMTAD",
        BS "DIMZIN", BS "DIMAZIN";
    [R2007, R2018] BS "DIMARCSYM";
    [R13, R2018]
        BD "DIMTXT", BD "DIMCEN", BD "DIMTSZ", BD "DIMALTF", BD "DIMLFAC", BD "DIMTVP",
        BD "DIMTFAC", BD "DIMGAP";
    [R13, R14] TV "DIMPOST", TV "DIMAPOST", TV "DIMBLK", TV "DIMBLK1", TV "DIMBLK2";
    [R2000, R2018]
        BD "DIMALTRND", B "DIMALT", BS "DIMALTD", B "DIMTOFL", B "DIMSAH", B "DIMTIX",
        B "DIMSOXD";
    [R13, R2018] CMC "DIMCLRD", CMC "DIMCLRE", CMC "DIMCLRT";
    [R2000, R2018]
        BS "DIMADEC", BS "DIMDEC", BS "DIMTDEC", BS "DIMALTU", BS "DIMALTTD", BS "DIMAUNIT",
        BS "DIMFRAC", BS "DIMLUNIT", BS "DIMDSEP", BS "DIMTMOVE", BS "DIMJUST", B "DIMSD1",
        B "DIMSD2", BS "DIMTOLJ", BS "DIMTZIN", BS "DIMALTZ", BS "DIMALTTZ", B "DIMUPT",
        BS "DIMATFIT";
    [R2007, R2018] B "DIMFXLON";
    [R2010, R2018]
        B "DIMTXTDIRECTION", BD "DIMALTMZF", TV "DIMALTMZS", BD "DIMMZF", TV "DIMMZS";
    [R2000, R2018]
        H "DIMTXSTY", H "DIMLDRBLK", H "DIMBLK", H "DIMBLK1", H "DIMBLK2";
    [R2007, R2018] H "DIMLTYPE", H "DIMLTEX1", H "DIMLTEX2";
    [R2000, R2018] BS "DIMLWD", BS "DIMLWE";
    [R13, R2018]
        H "BLOCK_CONTROL_OBJECT", H "LAYER_CONTROL_OBJECT", H "STYLE_CONTROL_OBJECT",
        H "LTYPE_CONTROL_OBJECT", H "VIEW_CONTROL_OBJECT", H "UCS_CONTROL_OBJECT",
        H "VPORT_CONTROL_OBJECT", H "APPID_CONTROL_OBJECT", H "DIMSTYLE_CONTROL_OBJECT";
    [R13, R2000] H "VX_CONTROL_OBJECT";
    [R13, R2018]
        H "DICTIONARY_ACAD_GROUP", H "DICTIONARY_ACAD_MLINESTYLE", H "DICTIONARY_NAMED_OBJECTS";
    [R2000, R2018]
        BS "TSTACKALIGN", BS "TSTACKSIZE", TV "HYPERLINKBASE", TV "STYLESHEET",
        H "DICTIONARY_LAYOUTS", H "DICTIONARY_PLOTSETTINGS", H "DICTIONARY_PLOTSTYLES";
    [R2004, R2018] H "DICTIONARY_MATERIALS", H "DICTIONARY_COLORS";
    [R2007, R2018] H "DICTIONARY_VISUALSTYLE";
    [R2013, R2018] H "UNKNOWN_DICTIONARY_R2013";
    [R2000, R2018]
        BL "FLAGS", BS "INSUNITS", BS "CEPSNTYPE", H "CPSNID" if "CEPSNTYPE" == 3,
        TV "FINGERPRINTGUID", TV "VERSIONGUID";
    [R2004, R2018]
        RC "SORTENTS", RC "INDEXCTL", RC "HIDETEXT", RC "XCLIPFRAME", RC "DIMASSOC",
        RC "HALOGAP", BS "OBSCUREDCOLOR", BS "INTERSECTIONCOLOR", RC "OBSCUREDLTYPE",
        RC "INTERSECTIONDISPLAY", TV "PROJECTNAME";
    [R13, R2018]
        H "BLOCK_RECORD_PAPER_SPACE", H "BLOCK_RECORD_MODEL_SPACE", H "LTYPE_BYLAYER",
        H "LTYPE_BYBLOCK", H "LTYPE_CONTINUOUS";
    [R2007, R2018]
        B "CAMERADISPLAY", BL "UNKNOWN_21", BL "UNKNOWN_22", BD "UNKNOWN_23",
        BD "STEPSPERSEC", BD "STEPSIZE", BD "3DDWFPREC", BD "LENSLENGTH", BD "CAMERAHEIGHT",
        RC "SOLIDHIST", RC "SHOWHIST", BD "PSOLWIDTH", BD "PSOLHEIGHT", BD "LOFTANG1",
        BD "LOFTANG2", BD "LOFTMAG1", BD "LOFTMAG2", BS "LOFTPARAM", RC "LOFTNORMALS",
        BD "LATITUDE", BD "LONGITUDE", BD "NORTHDIRECTION", BL "TIMEZONE",
        RC "LIGHTGLYPHDISPLAY", RC "TILEMODELIGHTSYNCH", RC "DWFFRAME", RC "DGNFRAME",
        B "UNKNOWN_24", CMC "INTERFERECOLOR", H "INTERFEREOBJVS", H "INTERFEREVPVS",
        H "DRAGVS", RC "CSHADOW", BD "UNKNOWN_25";
    [R14, R2004] BS "UNKNOWN_54", BS "UNKNOWN_55", BS "UNKNOWN_56", BS "UNKNOWN_57";
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_unique_within_each_version() {
        for v in Version::ALL {
            let mut seen = std::collections::HashSet::new();
            for var in VARS.iter().filter(|x| x.present_in(v)) {
                assert!(seen.insert(var.name), "{} twice in {v:?}", var.name);
            }
        }
    }
}
