use crate::bits::{BitIo, HandleRef, Point2, Point3};
use crate::error::Result;
use crate::objects::Body;
use crate::objects::fields;
use crate::version::Version;

/// The plot settings part of a LAYOUT (also the body of PLOTSETTINGS).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PlotSettings {
    pub page_setup_name: String,
    pub printer_config: String,
    pub plot_layout_flags: i16,
    /// Left, bottom, right, top (mm).
    pub margins: [f64; 4],
    pub paper_width: f64,
    pub paper_height: f64,
    pub paper_size: String,
    pub plot_origin: Point2,
    pub paper_units: i16,
    pub plot_rotation: i16,
    pub plot_type: i16,
    pub window_min: Point2,
    pub window_max: Point2,
    /// R13–R2000 (from R2004 it is a handle).
    pub plot_view_name: String,
    pub real_world_units: f64,
    pub drawing_units: f64,
    pub style_sheet: String,
    pub scale_type: i16,
    pub scale_factor: f64,
    pub paper_image_origin: Point2,
    /// R2004+.
    pub shade_plot_mode: i16,
    pub shade_plot_res_level: i16,
    pub shade_plot_custom_dpi: i16,
}

impl PlotSettings {
    pub fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        let v = s.version();
        s.tv(&mut self.page_setup_name)?;
        s.tv(&mut self.printer_config)?;
        s.bs(&mut self.plot_layout_flags)?;
        for m in &mut self.margins {
            s.bd(m)?;
        }
        s.bd(&mut self.paper_width)?;
        s.bd(&mut self.paper_height)?;
        s.tv(&mut self.paper_size)?;
        s.bd2(&mut self.plot_origin)?;
        s.bs(&mut self.paper_units)?;
        s.bs(&mut self.plot_rotation)?;
        s.bs(&mut self.plot_type)?;
        s.bd2(&mut self.window_min)?;
        s.bd2(&mut self.window_max)?;
        if v <= Version::R2000 {
            s.tv(&mut self.plot_view_name)?;
        }
        s.bd(&mut self.real_world_units)?;
        s.bd(&mut self.drawing_units)?;
        s.tv(&mut self.style_sheet)?;
        s.bs(&mut self.scale_type)?;
        s.bd(&mut self.scale_factor)?;
        s.bd2(&mut self.paper_image_origin)?;
        if v >= Version::R2004 {
            s.bs(&mut self.shade_plot_mode)?;
            s.bs(&mut self.shade_plot_res_level)?;
            s.bs(&mut self.shade_plot_custom_dpi)?;
        }
        Ok(())
    }
}

/// §20.4.84 LAYOUT.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Layout {
    pub plot: PlotSettings,
    pub name: String,
    pub tab_order: i32,
    pub flags: i16,
    pub ucs_origin: Point3,
    pub limits_min: Point2,
    pub limits_max: Point2,
    pub insertion_base: Point3,
    pub ucs_x_axis: Point3,
    pub ucs_y_axis: Point3,
    pub elevation: f64,
    pub ortho_view_type: i16,
    pub extents_min: Point3,
    pub extents_max: Point3,
    /// R2004+.
    pub plot_view: HandleRef,
    /// R2007+.
    pub visual_style: HandleRef,
    pub paper_space_block: HandleRef,
    pub last_active_viewport: HandleRef,
    pub base_ucs: HandleRef,
    pub named_ucs: HandleRef,
    /// R2004+.
    pub viewports: Vec<HandleRef>,
}

impl Body for Layout {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        let v = s.version();
        self.plot.io(s)?;
        s.tv(&mut self.name)?;
        s.bl(&mut self.tab_order)?;
        s.bs(&mut self.flags)?;
        s.bd3(&mut self.ucs_origin)?;
        s.rd2(&mut self.limits_min)?;
        s.rd2(&mut self.limits_max)?;
        s.bd3(&mut self.insertion_base)?;
        s.bd3(&mut self.ucs_x_axis)?;
        s.bd3(&mut self.ucs_y_axis)?;
        s.bd(&mut self.elevation)?;
        s.bs(&mut self.ortho_view_type)?;
        s.bd3(&mut self.extents_min)?;
        s.bd3(&mut self.extents_max)?;
        let mut nvp = self.viewports.len() as i32;
        if v >= Version::R2004 {
            // The spec says RL; files store a BL (see ERRATA.md).
            s.bl(&mut nvp)?;
            s.handle(&mut self.plot_view)?;
        }
        if v >= Version::R2007 {
            s.handle(&mut self.visual_style)?;
        }
        s.handle(&mut self.paper_space_block)?;
        s.handle(&mut self.last_active_viewport)?;
        s.handle(&mut self.base_ucs)?;
        s.handle(&mut self.named_ucs)?;
        if v >= Version::R2004 {
            fields::handles(s, nvp.max(0) as usize, &mut self.viewports)?;
        }
        Ok(())
    }
}
