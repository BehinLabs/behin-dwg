use crate::bits::{BitIo, CmColor, HandleRef, Point2, Point3};
use crate::error::Result;
use crate::objects::Body;
use crate::objects::fields;
use crate::version::Version;

/// §20.4.38 VIEWPORT ENTITY (34).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Viewport {
    pub center: Point3,
    pub width: f64,
    pub height: f64,
    // R2000+
    pub view_target: Point3,
    pub view_direction: Point3,
    pub twist_angle: f64,
    pub view_height: f64,
    pub lens_length: f64,
    pub front_clip: f64,
    pub back_clip: f64,
    pub snap_angle: f64,
    pub view_center: Point2,
    pub snap_base: Point2,
    pub snap_spacing: Point2,
    pub grid_spacing: Point2,
    pub circle_zoom: i16,
    /// R2007+.
    pub grid_major: i16,
    pub status_flags: i32,
    pub style_sheet: String,
    pub render_mode: u8,
    pub ucs_at_origin: bool,
    pub ucs_per_viewport: bool,
    pub ucs_origin: Point3,
    pub ucs_x_axis: Point3,
    pub ucs_y_axis: Point3,
    pub ucs_elevation: f64,
    pub ucs_ortho_view_type: i16,
    /// R2004+.
    pub shade_plot_mode: i16,
    /// R2007+.
    pub use_default_lights: bool,
    pub default_lighting_type: u8,
    pub brightness: f64,
    pub contrast: f64,
    pub ambient_color: CmColor,

    /// R13–R2000.
    pub viewport_entity_header: Option<HandleRef>,
    pub frozen_layers: Vec<HandleRef>,
    pub clip_boundary: HandleRef,
    pub named_ucs: HandleRef,
    pub base_ucs: HandleRef,
    /// R2007+.
    pub background: HandleRef,
    pub visual_style: HandleRef,
    pub shade_plot: HandleRef,
    pub sun: HandleRef,
}

impl Body for Viewport {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        let v = s.version();
        s.bd3(&mut self.center)?;
        s.bd(&mut self.width)?;
        s.bd(&mut self.height)?;
        let mut frozen = 0;
        if v >= Version::R2000 {
            s.bd3(&mut self.view_target)?;
            s.bd3(&mut self.view_direction)?;
            s.bd(&mut self.twist_angle)?;
            s.bd(&mut self.view_height)?;
            s.bd(&mut self.lens_length)?;
            s.bd(&mut self.front_clip)?;
            s.bd(&mut self.back_clip)?;
            s.bd(&mut self.snap_angle)?;
            s.rd2(&mut self.view_center)?;
            s.rd2(&mut self.snap_base)?;
            s.rd2(&mut self.snap_spacing)?;
            s.rd2(&mut self.grid_spacing)?;
            s.bs(&mut self.circle_zoom)?;
            if v >= Version::R2007 {
                s.bs(&mut self.grid_major)?;
            }
            frozen = fields::count_bl(s, self.frozen_layers.len())?;
            s.bl(&mut self.status_flags)?;
            s.tv(&mut self.style_sheet)?;
            s.rc(&mut self.render_mode)?;
            s.b(&mut self.ucs_at_origin)?;
            s.b(&mut self.ucs_per_viewport)?;
            s.bd3(&mut self.ucs_origin)?;
            s.bd3(&mut self.ucs_x_axis)?;
            s.bd3(&mut self.ucs_y_axis)?;
            s.bd(&mut self.ucs_elevation)?;
            s.bs(&mut self.ucs_ortho_view_type)?;
            if v >= Version::R2004 {
                s.bs(&mut self.shade_plot_mode)?;
            }
            if v >= Version::R2007 {
                s.b(&mut self.use_default_lights)?;
                s.rc(&mut self.default_lighting_type)?;
                s.bd(&mut self.brightness)?;
                s.bd(&mut self.contrast)?;
                s.cmc(&mut self.ambient_color)?;
            }
        }

        let header = |s: &mut S, h: &mut Option<HandleRef>| {
            crate::objects::common::io_opt_handle(s, true, h)
        };
        if v <= Version::R14 {
            return header(s, &mut self.viewport_entity_header);
        }
        fields::handles(s, frozen, &mut self.frozen_layers)?;
        s.handle(&mut self.clip_boundary)?;
        if v == Version::R2000 {
            header(s, &mut self.viewport_entity_header)?;
        }
        s.handle(&mut self.named_ucs)?;
        s.handle(&mut self.base_ucs)?;
        if v >= Version::R2007 {
            s.handle(&mut self.background)?;
            s.handle(&mut self.visual_style)?;
            s.handle(&mut self.shade_plot)?;
            s.handle(&mut self.sun)?;
        }
        Ok(())
    }
}
