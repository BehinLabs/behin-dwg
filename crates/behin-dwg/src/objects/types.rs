//! Fixed object type codes (§20.3). Codes ≥ 500 are looked up in the class table.

macro_rules! type_codes {
    ($($name:ident = $code:literal, $dxf:literal, $entity:literal;)*) => {
        $(
            #[doc = concat!("Fixed type code of `", $dxf, "` objects.")]
            pub const $name: u16 = $code;
        )*

        /// The DXF-style name of a fixed type code.
        pub fn fixed_name(code: u16) -> Option<&'static str> {
            match code { $($code => Some($dxf),)* _ => None }
        }

        /// Whether a fixed type code is an entity (as opposed to a non-graphical object).
        pub fn fixed_is_entity(code: u16) -> Option<bool> {
            match code { $($code => Some($entity),)* _ => None }
        }
        /// The fixed type code of a type name.
        pub fn fixed_code(name: &str) -> Option<u16> {
            match name { $($dxf => Some($code),)* _ => None }
        }
    };
}

type_codes! {
    UNUSED = 0, "UNUSED", false;
    TEXT = 1, "TEXT", true;
    ATTRIB = 2, "ATTRIB", true;
    ATTDEF = 3, "ATTDEF", true;
    BLOCK = 4, "BLOCK", true;
    ENDBLK = 5, "ENDBLK", true;
    SEQEND = 6, "SEQEND", true;
    INSERT = 7, "INSERT", true;
    MINSERT = 8, "MINSERT", true;
    VERTEX_2D = 0x0A, "VERTEX_2D", true;
    VERTEX_3D = 0x0B, "VERTEX_3D", true;
    VERTEX_MESH = 0x0C, "VERTEX_MESH", true;
    VERTEX_PFACE = 0x0D, "VERTEX_PFACE", true;
    VERTEX_PFACE_FACE = 0x0E, "VERTEX_PFACE_FACE", true;
    POLYLINE_2D = 0x0F, "POLYLINE_2D", true;
    POLYLINE_3D = 0x10, "POLYLINE_3D", true;
    ARC = 0x11, "ARC", true;
    CIRCLE = 0x12, "CIRCLE", true;
    LINE = 0x13, "LINE", true;
    DIMENSION_ORDINATE = 0x14, "DIMENSION_ORDINATE", true;
    DIMENSION_LINEAR = 0x15, "DIMENSION_LINEAR", true;
    DIMENSION_ALIGNED = 0x16, "DIMENSION_ALIGNED", true;
    DIMENSION_ANG3PT = 0x17, "DIMENSION_ANG3PT", true;
    DIMENSION_ANG2LN = 0x18, "DIMENSION_ANG2LN", true;
    DIMENSION_RADIUS = 0x19, "DIMENSION_RADIUS", true;
    DIMENSION_DIAMETER = 0x1A, "DIMENSION_DIAMETER", true;
    POINT = 0x1B, "POINT", true;
    FACE3D = 0x1C, "3DFACE", true;
    POLYLINE_PFACE = 0x1D, "POLYLINE_PFACE", true;
    POLYLINE_MESH = 0x1E, "POLYLINE_MESH", true;
    SOLID = 0x1F, "SOLID", true;
    TRACE = 0x20, "TRACE", true;
    SHAPE = 0x21, "SHAPE", true;
    VIEWPORT = 0x22, "VIEWPORT", true;
    ELLIPSE = 0x23, "ELLIPSE", true;
    SPLINE = 0x24, "SPLINE", true;
    REGION = 0x25, "REGION", true;
    SOLID3D = 0x26, "3DSOLID", true;
    BODY = 0x27, "BODY", true;
    RAY = 0x28, "RAY", true;
    XLINE = 0x29, "XLINE", true;
    DICTIONARY = 0x2A, "DICTIONARY", false;
    OLEFRAME = 0x2B, "OLEFRAME", true;
    MTEXT = 0x2C, "MTEXT", true;
    LEADER = 0x2D, "LEADER", true;
    TOLERANCE = 0x2E, "TOLERANCE", true;
    MLINE = 0x2F, "MLINE", true;
    BLOCK_CONTROL = 0x30, "BLOCK_CONTROL", false;
    BLOCK_HEADER = 0x31, "BLOCK_HEADER", false;
    LAYER_CONTROL = 0x32, "LAYER_CONTROL", false;
    LAYER = 0x33, "LAYER", false;
    STYLE_CONTROL = 0x34, "STYLE_CONTROL", false;
    STYLE = 0x35, "STYLE", false;
    LTYPE_CONTROL = 0x38, "LTYPE_CONTROL", false;
    LTYPE = 0x39, "LTYPE", false;
    VIEW_CONTROL = 0x3C, "VIEW_CONTROL", false;
    VIEW = 0x3D, "VIEW", false;
    UCS_CONTROL = 0x3E, "UCS_CONTROL", false;
    UCS = 0x3F, "UCS", false;
    VPORT_CONTROL = 0x40, "VPORT_CONTROL", false;
    VPORT = 0x41, "VPORT", false;
    APPID_CONTROL = 0x42, "APPID_CONTROL", false;
    APPID = 0x43, "APPID", false;
    DIMSTYLE_CONTROL = 0x44, "DIMSTYLE_CONTROL", false;
    DIMSTYLE = 0x45, "DIMSTYLE", false;
    VX_CONTROL = 0x46, "VX_CONTROL", false;
    VX_TABLE_RECORD = 0x47, "VX_TABLE_RECORD", false;
    GROUP = 0x48, "GROUP", false;
    MLINESTYLE = 0x49, "MLINESTYLE", false;
    OLE2FRAME = 0x4A, "OLE2FRAME", true;
    DUMMY = 0x4B, "DUMMY", false;
    LONG_TRANSACTION = 0x4C, "LONG_TRANSACTION", false;
    LWPOLYLINE = 0x4D, "LWPOLYLINE", true;
    HATCH = 0x4E, "HATCH", true;
    XRECORD = 0x4F, "XRECORD", false;
    ACDBPLACEHOLDER = 0x50, "ACDBPLACEHOLDER", false;
    VBA_PROJECT = 0x51, "VBA_PROJECT", false;
    LAYOUT = 0x52, "LAYOUT", false;
    ACAD_PROXY_ENTITY = 0x1F2, "ACAD_PROXY_ENTITY", true;
    ACAD_PROXY_OBJECT = 0x1F3, "ACAD_PROXY_OBJECT", false;
}
