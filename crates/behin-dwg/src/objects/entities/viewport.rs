use crate::bits::{BitIo, CmColor, HandleRef, Point2, Point3};
use crate::error::Result;
use crate::objects::Body;
use crate::objects::fields;
use crate::version::Version;

/// §20.4.38 VIEWPORT ENTITY (34).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Viewport {
    /// Centre of the viewport in paper space (WCS, DXF group 10).
    pub center: Point3,
    /// Width of the viewport in paper space units (DXF group 40).
    pub width: f64,
    /// Height of the viewport in paper space units (DXF group 41).
    pub height: f64,
    // R2000+
    /// Target point of the view in model space (DXF group 17).
    pub view_target: Point3,
    /// Direction from the target towards the camera (DXF group 16).
    pub view_direction: Point3,
    /// View twist angle in radians (DXF group 51 holds degrees).
    pub twist_angle: f64,
    /// Height of the view in model space units (DXF group 45).
    pub view_height: f64,
    /// Lens length in millimetres (DXF group 42).
    pub lens_length: f64,
    /// Front clipping plane offset from the target (DXF group 43).
    pub front_clip: f64,
    /// Back clipping plane offset from the target (DXF group 44).
    pub back_clip: f64,
    /// Snap angle in radians (DXF group 50 holds degrees).
    pub snap_angle: f64,
    /// View centre in the display coordinate system (DXF group 12).
    pub view_center: Point2,
    /// Snap base point (DXF group 13).
    pub snap_base: Point2,
    /// Snap spacing in X and Y (DXF group 14).
    pub snap_spacing: Point2,
    /// Grid spacing in X and Y (DXF group 15).
    pub grid_spacing: Point2,
    /// Circle zoom percent (DXF group 72).
    pub circle_zoom: i16,
    /// R2007+.
    pub grid_major: i16,
    /// Viewport status bit flags (DXF group 90), e.g. perspective, clipping, UCS follow.
    pub status_flags: i32,
    /// Plot style sheet name (DXF group 1).
    pub style_sheet: String,
    /// Render mode (DXF group 281).
    pub render_mode: u8,
    /// The UCS icon is shown at the UCS origin (DXF group 74).
    pub ucs_at_origin: bool,
    /// The UCS is saved with the viewport (DXF group 71).
    pub ucs_per_viewport: bool,
    /// UCS origin (DXF group 110).
    pub ucs_origin: Point3,
    /// UCS X axis direction (DXF group 111).
    pub ucs_x_axis: Point3,
    /// UCS Y axis direction (DXF group 112).
    pub ucs_y_axis: Point3,
    /// UCS elevation (DXF group 146).
    pub ucs_elevation: f64,
    /// Orthographic type of the UCS (DXF group 79).
    pub ucs_ortho_view_type: i16,
    /// R2004+.
    pub shade_plot_mode: i16,
    /// R2007+.
    pub use_default_lights: bool,
    /// Default lighting type (DXF group 282).
    pub default_lighting_type: u8,
    /// Viewport brightness (DXF group 141).
    pub brightness: f64,
    /// Viewport contrast (DXF group 142).
    pub contrast: f64,
    /// Ambient light colour (DXF groups 63 and 421).
    pub ambient_color: CmColor,

    /// R13–R2000.
    pub viewport_entity_header: Option<HandleRef>,
    /// Handles of the layers frozen in this viewport (DXF group 331).
    pub frozen_layers: Vec<HandleRef>,
    /// Handle of the entity that clips the viewport (DXF group 340).
    pub clip_boundary: HandleRef,
    /// Handle of the named UCS (DXF group 345).
    pub named_ucs: HandleRef,
    /// Handle of the UCS the named UCS is relative to (DXF group 346).
    pub base_ucs: HandleRef,
    /// R2007+.
    pub background: HandleRef,
    /// Handle of the visual style (R2007+, DXF group 348).
    pub visual_style: HandleRef,
    /// Handle of the shade plot object (R2007+, DXF group 333).
    pub shade_plot: HandleRef,
    /// Handle of the sun object (R2007+, DXF group 361).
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
