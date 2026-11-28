use crate::bits::{BitIo, HandleRef, Point2, Point3};
use crate::error::Result;
use crate::objects::Body;
use crate::objects::fields;
use crate::version::Version;

/// The plot settings part of a LAYOUT (also the body of PLOTSETTINGS).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PlotSettings {
    /// Page setup name (DXF 1).
    pub page_setup_name: String,
    /// Printer or plotter configuration name (DXF 2).
    pub printer_config: String,
    /// Plot layout flag bits (DXF 70).
    pub plot_layout_flags: i16,
    /// Left, bottom, right, top (mm).
    pub margins: [f64; 4],
    /// Paper width in millimetres (DXF 44).
    pub paper_width: f64,
    /// Paper height in millimetres (DXF 45).
    pub paper_height: f64,
    /// Canonical paper size name (DXF 4).
    pub paper_size: String,
    /// Plot origin offset in millimetres (DXF 46, 47).
    pub plot_origin: Point2,
    /// Paper units code (DXF 72): inches, millimetres or pixels.
    pub paper_units: i16,
    /// Plot rotation code (DXF 73).
    pub plot_rotation: i16,
    /// Plot type code (DXF 74): what area is plotted.
    pub plot_type: i16,
    /// Lower-left corner of the plot window (DXF 48, 49).
    pub window_min: Point2,
    /// Upper-right corner of the plot window (DXF 140, 141).
    pub window_max: Point2,
    /// R13–R2000 (from R2004 it is a handle).
    pub plot_view_name: String,
    /// Numerator of the custom print scale (DXF 142).
    pub real_world_units: f64,
    /// Denominator of the custom print scale (DXF 143).
    pub drawing_units: f64,
    /// Plot style sheet name (DXF 7).
    pub style_sheet: String,
    /// Standard scale type code (DXF 75).
    pub scale_type: i16,
    /// Standard scale factor (DXF 147).
    pub scale_factor: f64,
    /// Paper image origin (DXF 148, 149).
    pub paper_image_origin: Point2,
    /// R2004+.
    pub shade_plot_mode: i16,
    /// Shade plot resolution level (DXF 77).
    pub shade_plot_res_level: i16,
    /// Shade plot custom DPI (DXF 78).
    pub shade_plot_custom_dpi: i16,
}

impl PlotSettings {
    /// Read or write the plot settings fields for the current version.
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
    /// The plot settings of the layout.
    pub plot: PlotSettings,
    /// Layout name (DXF 1).
    pub name: String,
    /// Tab order of the layout (DXF 71); model space is 0.
    pub tab_order: i32,
    /// Layout flag bits (DXF 70).
    pub flags: i16,
    /// UCS origin (DXF 13).
    pub ucs_origin: Point3,
    /// Minimum limits (DXF 10).
    pub limits_min: Point2,
    /// Maximum limits (DXF 11).
    pub limits_max: Point2,
    /// Insertion base point (DXF 12).
    pub insertion_base: Point3,
    /// UCS X axis direction (DXF 16).
    pub ucs_x_axis: Point3,
    /// UCS Y axis direction (DXF 17).
    pub ucs_y_axis: Point3,
    /// UCS elevation (DXF 146).
    pub elevation: f64,
    /// Orthographic UCS type (DXF 76).
    pub ortho_view_type: i16,
    /// Minimum extents (DXF 14).
    pub extents_min: Point3,
    /// Maximum extents (DXF 15).
    pub extents_max: Point3,
    /// R2004+.
    pub plot_view: HandleRef,
    /// R2007+.
    pub visual_style: HandleRef,
    /// Handle of the layout's block table record (DXF 330).
    pub paper_space_block: HandleRef,
    /// Handle of the last active viewport (DXF 331).
    pub last_active_viewport: HandleRef,
    /// Handle of the base UCS (DXF 346).
    pub base_ucs: HandleRef,
    /// Handle of the named UCS (DXF 345).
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
