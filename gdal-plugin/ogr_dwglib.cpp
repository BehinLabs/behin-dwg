// A read-only OGR vector driver for DWG and DXF files, on top of the Rust
// reader (crates/dwg-gdal). One layer, "entities", with the drawing seen from
// above: lines, polygons (hatches, solid fills), points and text as points.

#include "gdal_priv.h"
#include "ogrsf_frmts.h"
#include "ogr_spatialref.h"
#include "cpl_conv.h"
#include "cpl_string.h"

#include <cstring>
#include <memory>

#include "dwg_gdal.h"

// GDAL 3.12 made the layer and dataset query methods const; older releases
// declare them without.
#if GDAL_VERSION_NUM >= GDAL_COMPUTE_VERSION(3, 12, 0)
#define DWG_CONST const
#else
#define DWG_CONST
#endif

namespace {

constexpr const char *DRIVER_NAME = "DWGLIB";

class DwgDataset;

class DwgLayer final : public OGRLayer {
  public:
    DwgLayer(DwgDs *ds, const char *name, const char *crs) : m_ds(ds), m_count(dwg_ds_count(ds)) {
        m_defn = new OGRFeatureDefn(name);
        m_defn->Reference();
        m_defn->SetGeomType(wkbSetZ(wkbUnknown));
        auto add = [&](const char *n, OGRFieldType t) {
            OGRFieldDefn f(n, t);
            m_defn->AddFieldDefn(&f);
        };
        add("Layer", OFTString);
        add("EntityHandle", OFTString);
        add("EntityType", OFTString);
        add("Color", OFTString);
        add("Text", OFTString);
        add("Height", OFTReal);
        add("Rotation", OFTReal);
        if (crs && *crs) {
            m_srs = new OGRSpatialReference();
            m_srs->SetAxisMappingStrategy(OAMS_TRADITIONAL_GIS_ORDER);
            if (m_srs->SetFromUserInput(crs) != OGRERR_NONE) {
                CPLError(CE_Warning, CPLE_AppDefined, "DWGLIB: cannot use CRS %s", crs);
                m_srs->Release();
                m_srs = nullptr;
            }
        }
        if (m_defn->GetGeomFieldCount() > 0) {
            m_defn->GetGeomFieldDefn(0)->SetSpatialRef(m_srs);
        }
        SetDescription(name);
    }

    ~DwgLayer() override {
        if (m_srs) m_srs->Release();
        m_defn->Release();
    }

    DWG_CONST OGRFeatureDefn *GetLayerDefn() DWG_CONST override { return m_defn; }
    DWG_CONST OGRSpatialReference *GetSpatialRef() DWG_CONST override { return m_srs; }
    void ResetReading() override { m_next = 0; }

    int TestCapability(const char *cap) DWG_CONST override {
        if (EQUAL(cap, OLCFastFeatureCount)) return !m_poFilterGeom && !m_poAttrQuery;
        if (EQUAL(cap, OLCRandomRead)) return TRUE;
        if (EQUAL(cap, OLCStringsAsUTF8)) return TRUE;
        return FALSE;
    }

    GIntBig GetFeatureCount(int force) override {
        if (!m_poFilterGeom && !m_poAttrQuery) return static_cast<GIntBig>(m_count);
        return OGRLayer::GetFeatureCount(force);
    }

    OGRFeature *GetFeature(GIntBig fid) override {
        if (fid < 0 || static_cast<size_t>(fid) >= m_count) return nullptr;
        return Make(static_cast<size_t>(fid));
    }

    OGRFeature *GetNextFeature() override {
        while (m_next < m_count) {
            OGRFeature *f = Make(m_next++);
            if (!f) continue;
            if ((!m_poFilterGeom || FilterGeometry(f->GetGeometryRef())) &&
                (!m_poAttrQuery || m_poAttrQuery->Evaluate(f))) {
                return f;
            }
            delete f;
        }
        return nullptr;
    }

  private:
    OGRFeature *Make(size_t i) {
        DwgFeature d;
        if (!dwg_ds_feature(m_ds, i, &d)) return nullptr;
        auto *f = new OGRFeature(m_defn);
        f->SetFID(static_cast<GIntBig>(i));
        f->SetField(0, d.layer);
        char buf[32];
        snprintf(buf, sizeof buf, "%llX", static_cast<unsigned long long>(d.handle));
        f->SetField(1, buf);
        f->SetField(2, d.type_name);
        if (d.color != 0xFFFFFFFFu) {
            snprintf(buf, sizeof buf, "#%06x", d.color);
            f->SetField(3, buf);
        }
        if (d.text) {
            f->SetField(4, d.text);
            f->SetField(5, d.height);
            f->SetField(6, d.rotation);
        }
        OGRGeometry *g = nullptr;
        if (OGRGeometryFactory::createFromWkb(d.wkb, m_srs, &g, d.wkb_len) == OGRERR_NONE && g) {
            f->SetGeometryDirectly(g);
        }
        return f;
    }

    DwgDs *m_ds;
    size_t m_count;
    size_t m_next = 0;
    OGRFeatureDefn *m_defn = nullptr;
    OGRSpatialReference *m_srs = nullptr;
};

class DwgDataset final : public GDALDataset {
  public:
    ~DwgDataset() override {
        m_layer.reset();
        if (m_ds) dwg_ds_close(m_ds);
    }

    bool Load(const char *path, const char *crs) {
        char err[512] = "";
        m_ds = dwg_ds_open(path, err, sizeof err);
        if (!m_ds) {
            CPLError(CE_Failure, CPLE_OpenFailed, "DWGLIB: %s: %s", path, err);
            return false;
        }
        m_layer = std::make_unique<DwgLayer>(m_ds, "entities", crs);
        return true;
    }

    int GetLayerCount() DWG_CONST override { return 1; }
    DWG_CONST OGRLayer *GetLayer(int i) DWG_CONST override { return i == 0 ? m_layer.get() : nullptr; }
    int TestCapability(const char *) DWG_CONST override { return FALSE; }

  private:
    DwgDs *m_ds = nullptr;
    std::unique_ptr<DwgLayer> m_layer;
};

bool HasExt(const char *name, const char *ext) {
    const char *dot = strrchr(name, '.');
    return dot && EQUAL(dot + 1, ext);
}

int Identify(GDALOpenInfo *oi) {
    if (oi->bIsDirectory || oi->nHeaderBytes < 8 || !oi->pabyHeader) return FALSE;
    const char *h = reinterpret_cast<const char *>(oi->pabyHeader);
    // DWG: "AC1" and a version, "AC1009" ... "AC1032".
    if (oi->nHeaderBytes >= 6 && strncmp(h, "AC10", 4) == 0 && HasExt(oi->pszFilename, "dwg")) return TRUE;
    if (oi->nHeaderBytes >= 6 && strncmp(h, "AC1.", 4) == 0 && HasExt(oi->pszFilename, "dwg")) return TRUE;
    if (HasExt(oi->pszFilename, "dxf")) {
        if (strncmp(h, "AutoCAD Binary DXF", 18) == 0) return TRUE;
        // ASCII: group code 0, then SECTION, within the first bytes.
        for (int i = 0; i + 7 < oi->nHeaderBytes; ++i) {
            if (strncmp(h + i, "SECTION", 7) == 0) return TRUE;
        }
    }
    return FALSE;
}

GDALDataset *Open(GDALOpenInfo *oi) {
    if (!Identify(oi) || oi->eAccess == GA_Update) return nullptr;
    auto ds = std::make_unique<DwgDataset>();
    const char *crs = CSLFetchNameValue(oi->papszOpenOptions, "CRS");
    if (!ds->Load(oi->pszFilename, crs)) return nullptr;
    return ds.release();
}

}  // namespace

extern "C" void GDALRegisterMe() {
    if (GDALGetDriverByName(DRIVER_NAME)) return;
    auto *d = new GDALDriver();
    d->SetDescription(DRIVER_NAME);
    d->SetMetadataItem(GDAL_DCAP_VECTOR, "YES");
    d->SetMetadataItem(GDAL_DMD_LONGNAME, "AutoCAD DWG/DXF (dwg library, read only)");
    d->SetMetadataItem(GDAL_DMD_EXTENSIONS, "dwg dxf");
    d->SetMetadataItem(GDAL_DMD_OPENOPTIONLIST,
                       "<OpenOptionList>"
                       "  <Option name='CRS' type='string' description='Coordinate system of the drawing, "
                       "for example EPSG:32639 (DWG files do not carry one)'/>"
                       "</OpenOptionList>");
    d->pfnOpen = Open;
    d->pfnIdentify = Identify;
    GetGDALDriverManager()->RegisterDriver(d);
}
