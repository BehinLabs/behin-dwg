//! Data shared by all objects (§20.1) and by all entities (§20.2, §20.4.1–20.4.2).
//!
//! Both are read through [`BitIo`], so the handle-stream parts land in the handle
//! stream automatically. The handle stream is independent of the data stream, so
//! each common block can do its handles right after its data.

use crate::bits::{BitIo, HandleRef};
use crate::error::Result;
use crate::version::Version;

/// Entity colour (`CMC` before R2004, `ENC` from R2004; §2.11).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EntityColor {
    /// The raw `BS`. From R2004 the high bits are flags: 0x8000 → RGB follows (unless 0x4000 is also set),
    /// 0x4000 → colour-book handle in the handle stream, 0x2000 → transparency follows.
    pub raw: i16,
    /// RGB value (`0x00RRGGBB`); read only when the RGB flag is set and the colour-book flag is not.
    pub rgb: u32,
    /// Raw transparency `BL` (alpha and type bits); read only when the transparency flag is set.
    pub transparency: u32,
}

impl EntityColor {
    /// Flag bit in `raw`: an RGB `BL` follows.
    pub const HAS_RGB: u16 = 0x8000;
    /// Flag bit in `raw`: the colour is a colour-book entry, referenced by handle.
    pub const HAS_BOOK: u16 = 0x4000;
    /// Flag bit in `raw`: a transparency `BL` follows.
    pub const HAS_TRANSPARENCY: u16 = 0x2000;

    /// ACI colour index (0 = BYBLOCK, 256 = BYLAYER).
    pub fn index(&self) -> i16 {
        (self.raw as u16 & 0x1FF) as i16
    }

    fn flags(&self, v: Version) -> u16 {
        if v >= Version::R2004 {
            self.raw as u16 & 0xE000
        } else {
            0
        }
    }

    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        s.bs(&mut self.raw)?;
        let flags = self.flags(s.version());
        // A colour-book colour (0x4000) has its RGB value in the AcDbColor
        // object the handle refers to, not in the entity.
        if flags & Self::HAS_RGB != 0 && flags & Self::HAS_BOOK == 0 {
            let mut v = self.rgb as i32;
            s.bl(&mut v)?;
            self.rgb = v as u32;
        }
        if flags & Self::HAS_TRANSPARENCY != 0 {
            let mut v = self.transparency as i32;
            s.bl(&mut v)?;
            self.transparency = v as u32;
        }
        Ok(())
    }
}

/// Common data of non-entity objects (§20.1), after the frame prefix.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ObjectCommon {
    /// Number of reactor handles in the handle stream.
    pub num_reactors: i32,
    /// R2004+: no xdictionary handle is stored.
    pub xdic_missing: bool,
    /// R2013+: binary data in the AcDsPrototype_1b section.
    pub has_ds_data: bool,
    /// Handle of the owning object.
    pub owner: HandleRef,
    /// Reactor handles (objects notified when this one changes).
    pub reactors: Vec<HandleRef>,
    /// Extension dictionary handle; `None` when not stored.
    pub xdictionary: Option<HandleRef>,
}

impl ObjectCommon {
    /// Read or write the common data and handles, in the stream order of the current version.
    pub fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        let v = s.version();
        s.bl(&mut self.num_reactors)?;
        if v >= Version::R2004 {
            s.b(&mut self.xdic_missing)?;
        }
        if v >= Version::R2013 {
            s.b(&mut self.has_ds_data)?;
        }
        s.handle(&mut self.owner)?;
        io_reactors(s, self.num_reactors, &mut self.reactors)?;
        io_opt_handle(
            s,
            v < Version::R2004 || !self.xdic_missing,
            &mut self.xdictionary,
        )
    }
}

/// Common entity data (§20.4.1) and handles (§20.4.2), after the frame prefix.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EntityCommon {
    /// 0: owner handle present; 1: paper space; 2: model space.
    pub entmode: u8,
    /// Number of reactor handles in the handle stream.
    pub num_reactors: i32,
    /// R2004+: no xdictionary handle is stored.
    pub xdic_missing: bool,
    /// R2013+: binary data in the AcDsPrototype_1b section.
    pub has_ds_data: bool,
    /// R13–R14: 1 if the linetype is BYLAYER (no linetype handle).
    pub is_bylayer_ltype: bool,
    /// 1 if the previous/next entity links are the defaults (not stored, and
    /// always true, from R2004).
    pub no_links: bool,
    /// Entity colour (BYLAYER, BYBLOCK, ACI index, RGB or colour-book).
    pub color: EntityColor,
    /// Linetype scale of this entity (DXF 48).
    pub ltype_scale: f64,
    /// R2000+: 0 BYLAYER, 1 BYBLOCK, 2 CONTINUOUS, 3 handle present.
    pub ltype_flags: u8,
    /// R2000+: 0 BYLAYER, 1 BYBLOCK, 2 CONTINUOUS, 3 handle present.
    pub plotstyle_flags: u8,
    /// R2007+: 0 BYLAYER, 1 BYBLOCK, 2 global, 3 handle present.
    pub material_flags: u8,
    /// R2007+.
    pub shadow_flags: u8,
    /// R2010+.
    pub has_full_visual_style: bool,
    /// R2010+: a face visual style handle is stored.
    pub has_face_visual_style: bool,
    /// R2010+: an edge visual style handle is stored.
    pub has_edge_visual_style: bool,
    /// Invisibility flag (DXF 60); 0 = visible, 1 = invisible.
    pub invisible: i16,
    /// R2000+: lineweight (raw `RC` index).
    pub lineweight: u8,

    /// Owner handle; stored only when `entmode` is 0, otherwise the owner is the paper-space or model-space block.
    pub owner: Option<HandleRef>,
    /// Reactor handles (objects notified when this entity changes).
    pub reactors: Vec<HandleRef>,
    /// Extension dictionary handle; `None` when not stored.
    pub xdictionary: Option<HandleRef>,
    /// Handle of the entity's layer (DXF 8).
    pub layer: HandleRef,
    /// Linetype handle (DXF 6); present only when the linetype is not BYLAYER/BYBLOCK/CONTINUOUS.
    pub ltype: Option<HandleRef>,
    /// R13–R2000 when `no_links` is false.
    pub prev_entity: Option<HandleRef>,
    /// Handle of the next entity in the owner's list (see `prev_entity`).
    pub next_entity: Option<HandleRef>,
    /// R2004+ when the colour has a colour-book reference.
    pub color_book: Option<HandleRef>,
    /// Material handle (DXF 347); R2007+ when `material_flags` is 3.
    pub material: Option<HandleRef>,
    /// Plot style handle (DXF 390); R2000+ when `plotstyle_flags` is 3.
    pub plotstyle: Option<HandleRef>,
    /// Full visual style handle; R2010+ when `has_full_visual_style` is set.
    pub full_visual_style: Option<HandleRef>,
    /// Face visual style handle; R2010+ when `has_face_visual_style` is set.
    pub face_visual_style: Option<HandleRef>,
    /// Edge visual style handle; R2010+ when `has_edge_visual_style` is set.
    pub edge_visual_style: Option<HandleRef>,
}

impl EntityCommon {
    /// Read or write the common entity data and then its handles, in the stream order of the current version.
    pub fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        let v = s.version();
        s.bb(&mut self.entmode)?;
        s.bl(&mut self.num_reactors)?;
        if v >= Version::R2004 {
            s.b(&mut self.xdic_missing)?;
        }
        if v >= Version::R2013 {
            s.b(&mut self.has_ds_data)?;
        }
        if v <= Version::R14 {
            s.b(&mut self.is_bylayer_ltype)?;
        }
        // The spec lists this bit for all versions, but R2004+ files don't store
        // it (links are never used there).
        if v <= Version::R2000 {
            s.b(&mut self.no_links)?;
        } else {
            self.no_links = true;
        }
        self.color.io(s)?;
        s.bd(&mut self.ltype_scale)?;
        // R2007+ stores the material and shadow flags before the plot style
        // flags (the spec lists plot style first; see ERRATA.md).
        if v >= Version::R2000 {
            s.bb(&mut self.ltype_flags)?;
        }
        if v >= Version::R2007 {
            s.bb(&mut self.material_flags)?;
            s.rc(&mut self.shadow_flags)?;
        }
        if v >= Version::R2000 {
            s.bb(&mut self.plotstyle_flags)?;
        }
        if v >= Version::R2010 {
            s.b(&mut self.has_full_visual_style)?;
            s.b(&mut self.has_face_visual_style)?;
            s.b(&mut self.has_edge_visual_style)?;
        }
        s.bs(&mut self.invisible)?;
        if v >= Version::R2000 {
            s.rc(&mut self.lineweight)?;
        }

        // Handle stream (§20.4.2).
        io_opt_handle(s, self.entmode == 0, &mut self.owner)?;
        io_reactors(s, self.num_reactors, &mut self.reactors)?;
        io_opt_handle(
            s,
            v < Version::R2004 || !self.xdic_missing,
            &mut self.xdictionary,
        )?;
        if v <= Version::R14 {
            s.handle(&mut self.layer)?;
            io_opt_handle(s, !self.is_bylayer_ltype, &mut self.ltype)?;
        }
        if v <= Version::R2000 {
            io_opt_handle(s, !self.no_links, &mut self.prev_entity)?;
            io_opt_handle(s, !self.no_links, &mut self.next_entity)?;
        }
        if v >= Version::R2004 {
            let book = self.color.flags(v) & EntityColor::HAS_BOOK != 0;
            io_opt_handle(s, book, &mut self.color_book)?;
        }
        if v >= Version::R2000 {
            s.handle(&mut self.layer)?;
            io_opt_handle(s, self.ltype_flags == 3, &mut self.ltype)?;
        }
        if v >= Version::R2007 {
            io_opt_handle(s, self.material_flags == 3, &mut self.material)?;
        }
        if v >= Version::R2000 {
            io_opt_handle(s, self.plotstyle_flags == 3, &mut self.plotstyle)?;
        }
        if v >= Version::R2010 {
            io_opt_handle(s, self.has_full_visual_style, &mut self.full_visual_style)?;
            io_opt_handle(s, self.has_face_visual_style, &mut self.face_visual_style)?;
            io_opt_handle(s, self.has_edge_visual_style, &mut self.edge_visual_style)?;
        }
        Ok(())
    }
}

/// Read/write a handle that is present only when `present` is true.
pub fn io_opt_handle<S: BitIo>(s: &mut S, present: bool, h: &mut Option<HandleRef>) -> Result<()> {
    if present {
        let mut v = h.unwrap_or_default();
        s.handle(&mut v)?;
        *h = Some(v);
    } else if s.is_reading() {
        *h = None;
    }
    Ok(())
}

/// Read/write `count` handles. Reading never trusts `count` for preallocation.
pub fn io_handles<S: BitIo>(s: &mut S, count: i32, v: &mut Vec<HandleRef>) -> Result<()> {
    let count = count.max(0) as usize;
    if s.is_reading() {
        v.clear();
        for _ in 0..count {
            let mut h = HandleRef::default();
            s.handle(&mut h)?;
            v.push(h);
        }
    } else {
        v.resize(count, HandleRef::default());
        for h in v.iter_mut() {
            s.handle(h)?;
        }
    }
    Ok(())
}

fn io_reactors<S: BitIo>(s: &mut S, count: i32, v: &mut Vec<HandleRef>) -> Result<()> {
    io_handles(s, count, v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bits::{BitReader, Ctx, Decoder, Encoder};

    /// A colour-book colour (flags 0x8000 and 0x4000) has no RGB value in the
    /// entity: the next field is the linetype scale.
    #[test]
    fn a_colour_book_colour_has_no_rgb_in_the_entity() {
        let ctx = Ctx::new(Version::R2018);
        let mut e = Encoder::new(ctx);
        let mut raw = 0xC091_u16 as i16;
        e.bs(&mut raw).unwrap();
        let mut scale = 2.5;
        e.bd(&mut scale).unwrap();
        let bytes = e.data.as_bytes().to_vec();

        let mut d = Decoder::new(BitReader::new(&bytes), ctx);
        let mut back = EntityColor::default();
        back.io(&mut d).unwrap();
        let mut s = 0.0;
        d.bd(&mut s).unwrap();
        assert_eq!(back.index(), 0x91);
        assert_eq!(s, 2.5);
    }
}
