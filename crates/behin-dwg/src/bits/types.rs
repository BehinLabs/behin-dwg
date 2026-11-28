//! Value types produced by the bit codes in spec §2.

/// An absolute object handle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Handle(pub u64);

/// A handle reference as stored in the file (§2.13): `CODE.COUNTER.BYTES`.
///
/// The code and value are kept exactly as stored so the reference can be written
/// back identically. For codes 0x2–0x5 the value is the absolute handle; for the
/// offset codes 0x6, 0x8, 0xA and 0xC it is relative to a reference handle
/// (normally the handle of the object containing the reference).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct HandleRef {
    /// Reference code (0x2 to 0x5 absolute, 0x6, 0x8, 0xA and 0xC relative).
    pub code: u8,
    /// Handle value as stored: an absolute handle or an offset, depending on `code`.
    pub value: u64,
}

impl HandleRef {
    /// Code 2: soft owner.
    pub const SOFT_OWNER: u8 = 2;
    /// Code 3: hard owner.
    pub const HARD_OWNER: u8 = 3;
    /// Code 4: soft pointer.
    pub const SOFT_POINTER: u8 = 4;
    /// Code 5: hard pointer.
    pub const HARD_POINTER: u8 = 5;

    /// A reference with the given code and stored value.
    pub const fn new(code: u8, value: u64) -> Self {
        HandleRef { code, value }
    }

    /// The null reference (any code, value 0, no offset semantics).
    pub const fn is_null(&self) -> bool {
        self.value == 0 && !matches!(self.code, 0x6 | 0x8)
    }

    /// Resolve to an absolute handle. `reference` is the handle the offset codes are
    /// relative to. Returns `None` for unknown codes or arithmetic overflow.
    pub fn resolve(&self, reference: Handle) -> Option<Handle> {
        let r = reference.0;
        let h = match self.code {
            0x0..=0x5 => self.value,
            0x6 => r.checked_add(1)?,
            0x8 => r.checked_sub(1)?,
            0xA => r.checked_add(self.value)?,
            0xC => r.checked_sub(self.value)?,
            _ => return None,
        };
        Some(Handle(h))
    }
}

/// A 2D point (or vector) of doubles.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Point2 {
    /// X coordinate.
    pub x: f64,
    /// Y coordinate.
    pub y: f64,
}

/// A 3D point (or vector) of doubles.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Point3 {
    /// X coordinate.
    pub x: f64,
    /// Y coordinate.
    pub y: f64,
    /// Z coordinate.
    pub z: f64,
}

impl Point3 {
    /// The unit vector (0, 0, 1), the default extrusion/normal.
    pub const Z_AXIS: Point3 = Point3 {
        x: 0.0,
        y: 0.0,
        z: 1.0,
    };

    /// A point from its coordinates.
    pub const fn new(x: f64, y: f64, z: f64) -> Self {
        Point3 { x, y, z }
    }

    /// Bitwise equality (distinguishes -0.0 and NaN payloads), used when choosing
    /// a compact encoding so that the value written back is bit-identical.
    pub fn bits_eq(&self, o: &Point3) -> bool {
        self.x.to_bits() == o.x.to_bits()
            && self.y.to_bits() == o.y.to_bits()
            && self.z.to_bits() == o.z.to_bits()
    }
}

/// `CMC` colour (§2.11). For R15 and earlier only `index` is stored.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CmColor {
    /// AutoCAD Color Index (ACI) value.
    pub index: i16,
    /// R2004+: RGB value (BL).
    pub rgb: u32,
    /// R2004+: colour byte; `&1` → name follows, `&2` → book name follows.
    pub flags: u8,
    /// Color name (R2004+, present when `flags & 1`).
    pub name: String,
    /// Color book name (R2004+, present when `flags & 2`).
    pub book: String,
}
