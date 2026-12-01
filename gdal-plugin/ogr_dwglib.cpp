// An OGR vector driver for DWG and DXF files, on top of the Rust library
// (crates/dwg-gdal). Reading: one layer, "entities", with the drawing seen
// from above: lines, polygons (hatches, solid fills), points and text as
// points. Writing (Create): every layer's features go into one drawing, saved
// when the dataset closes. Files are read and written through GDAL's virtual
// file systems (VSI), so /vsimem/, /vsizip/, /vsis3/ ... work like local paths.

#include "gdal_priv.h"
#include "ogrsf_frmts.h"
#include "ogr_spatialref.h"
#include "cpl_conv.h"
#include "cpl_string.h"
#include "cpl_vsi.h"

#include <cmath>
#include <cstdlib>
#include <cstring>
#include <memory>
#include <string>
#include <vector>

#include "dwg_gdal.h"

// GDAL 3.12 made the layer and dataset query methods const; older releases
// declare them without.
#if GDAL_VERSION_NUM >= GDAL_COMPUTE_VERSION(3, 12, 0)
#define DWG_CONST const
#else
#define DWG_CONST
#endif
// pfnCreate and pfnCreateCopy take the options as CSLConstList only from
// GDAL 3.13; earlier releases take char **.
#if GDAL_VERSION_NUM >= GDAL_COMPUTE_VERSION(3, 13, 0)
#define DWG_OPTIONS CSLConstList
#else
#define DWG_OPTIONS char **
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
        // Read through VSI, not the C library: the Rust reader gets the bytes.
        GByte *data = nullptr;
        vsi_l_offset size = 0;
        if (!VSIIngestFile(nullptr, path, &data, &size, -1)) {
            CPLError(CE_Failure, CPLE_OpenFailed, "DWGLIB: %s: cannot read the file", path);
            return false;
        }
        char err[512] = "";
        m_ds = dwg_ds_open_mem(data, static_cast<size_t>(size), err, sizeof err);
        VSIFree(data);
        if (!m_ds) {
            CPLError(CE_Failure, CPLE_OpenFailed, "DWGLIB: %s: %s", path, err);
            return false;
        }
        // An open option wins; else the drawing's own coordinate system.
        char embedded[32] = "";
        if (!(crs && *crs)) {
            if (uint32_t epsg = dwg_ds_epsg(m_ds)) {
                snprintf(embedded, sizeof embedded, "EPSG:%u", epsg);
                crs = embedded;
            }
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
    // DWG: "AC10" and the rest of the version, "AC1009" ... "AC1032".
    if (oi->nHeaderBytes >= 6 && strncmp(h, "AC10", 4) == 0 && HasExt(oi->pszFilename, "dwg")) return TRUE;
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

// ---- Writing -------------------------------------------------------------

class DwgWriteDataset;

class DwgWriteLayer final : public OGRLayer {
  public:
    DwgWriteLayer(DwgWriteDataset *ds, const char *name, OGRwkbGeometryType gt, const OGRSpatialReference *srs)
        : m_owner(ds) {
        m_defn = new OGRFeatureDefn(name);
        m_defn->Reference();
        m_defn->SetGeomType(gt == wkbNone ? gt : wkbSetZ(gt));  // heights are kept
        if (srs && m_defn->GetGeomFieldCount() > 0) {
            m_defn->GetGeomFieldDefn(0)->SetSpatialRef(srs);
        }
        SetDescription(name);
    }
    ~DwgWriteLayer() override { m_defn->Release(); }

    DWG_CONST OGRFeatureDefn *GetLayerDefn() DWG_CONST override { return m_defn; }
    void ResetReading() override {}
    OGRFeature *GetNextFeature() override { return nullptr; }

    int TestCapability(const char *cap) DWG_CONST override {
        return EQUAL(cap, OLCSequentialWrite) || EQUAL(cap, OLCCreateField) || EQUAL(cap, OLCStringsAsUTF8) ||
               EQUAL(cap, OLCZGeometries);
    }

    // Any field may be created; "Layer", "Color", "Text", "Height" and "Rotation"
    // (any case) are the ones the drawing uses, the others are dropped.
    OGRErr CreateField(const OGRFieldDefn *f, int) override {
        m_defn->AddFieldDefn(f);
        return OGRERR_NONE;
    }

    OGRErr ICreateFeature(OGRFeature *f) override;

  private:
    DwgWriteDataset *m_owner;
    OGRFeatureDefn *m_defn = nullptr;
    GIntBig m_next = 0;
};

class DwgWriteDataset final : public GDALDataset {
  public:
    DwgWriteDataset(const char *path, const char *version)
        : m_path(path), m_version(version ? version : ""), m_wr(dwg_wr_new()) {}

    ~DwgWriteDataset() override {
        // Normally written by FlushCache(true) from GDALClose.
        FlushCache(true);
        dwg_wr_free(m_wr);
    }

    CPLErr FlushCache(bool bAtClosing) override {
        CPLErr e = GDALDataset::FlushCache(bAtClosing);
        if (!bAtClosing || m_written) return e;
        m_written = true;
        char err[512] = "";
        uint8_t *buf = nullptr;
        size_t len = 0;
        int r = dwg_wr_finish_mem(m_wr, HasExt(m_path.c_str(), "dxf") ? 1 : 0,
                                  m_version.empty() ? nullptr : m_version.c_str(), &buf, &len, err, sizeof err);
        if (!r) {
            CPLError(CE_Failure, CPLE_AppDefined, "DWGLIB: cannot write %s: %s", m_path.c_str(), err);
            return CE_Failure;
        }
        const bool saved = Save(buf, len);
        dwg_buf_free(buf, len);
        if (!saved) return CE_Failure;
        if (r == 2) {
            CPLError(CE_Warning, CPLE_AppDefined,
                     "DWGLIB: the coordinate system is not stored: it needs VERSION=R2010 or later");
        }
        return e;
    }

    // Writes the file through VSI. False (with a GDAL error) when it cannot.
    bool Save(const uint8_t *buf, size_t len) {
        VSILFILE *fp = VSIFOpenL(m_path.c_str(), "wb");
        if (!fp) {
            CPLError(CE_Failure, CPLE_OpenFailed, "DWGLIB: cannot create %s", m_path.c_str());
            return false;
        }
        bool ok = VSIFWriteL(buf, 1, len, fp) == len;
        ok = VSIFCloseL(fp) == 0 && ok;
        if (!ok) CPLError(CE_Failure, CPLE_FileIO, "DWGLIB: cannot write %s", m_path.c_str());
        return ok;
    }

    int GetLayerCount() DWG_CONST override { return static_cast<int>(m_layers.size()); }
    DWG_CONST OGRLayer *GetLayer(int i) DWG_CONST override {
        return i >= 0 && static_cast<size_t>(i) < m_layers.size() ? m_layers[i].get() : nullptr;
    }
    int TestCapability(const char *cap) DWG_CONST override {
        return EQUAL(cap, ODsCCreateLayer) || EQUAL(cap, ODsCZGeometries);
    }

    bool Add(const char *layer, uint32_t color, const char *text, double height, double rotation, const uint8_t *wkb,
             size_t len) {
        char err[512] = "";
        if (!dwg_wr_add(m_wr, layer, color, text, height, rotation, wkb, len, err, sizeof err)) {
            CPLError(CE_Failure, CPLE_AppDefined, "DWGLIB: %s", err);
            return false;
        }
        return true;
    }

    // Stores the coordinate system of the first layer that has one, if EPSG
    // names it.
    void SetCrs(const OGRSpatialReference *srs) {
        if (m_crs_set || !srs) return;
        m_crs_set = true;
        const char *auth = srs->GetAuthorityName(nullptr);
        const char *code = srs->GetAuthorityCode(nullptr);
        int epsg = (auth && code && EQUAL(auth, "EPSG")) ? atoi(code) : 0;
        if (!epsg) {
            // Not tagged: let PROJ look for an equal one.
            OGRSpatialReference copy(*srs);
            if (copy.AutoIdentifyEPSG() == OGRERR_NONE && copy.GetAuthorityCode(nullptr)) {
                epsg = atoi(copy.GetAuthorityCode(nullptr));
            }
        }
        if (!epsg) {
            CPLError(CE_Warning, CPLE_AppDefined,
                     "DWGLIB: the coordinate system has no EPSG code, so it is not stored in the file");
            return;
        }
        const bool geographic = srs->IsGeographic() != 0;
        int units = 0;
        if (!geographic) {
            double m = srs->GetLinearUnits();
            if (fabs(m - 1.0) < 1e-9) units = 6;
            else if (fabs(m - 0.3048) < 1e-4) units = 2;
        }
        const char *name = srs->GetName();
        dwg_wr_set_crs(m_wr, static_cast<uint32_t>(epsg), name, geographic, units);
    }

  protected:
#if GDAL_VERSION_NUM >= GDAL_COMPUTE_VERSION(3, 10, 0)
    OGRLayer *ICreateLayer(const char *name, const OGRGeomFieldDefn *g, CSLConstList) override {
        const OGRSpatialReference *srs = g ? g->GetSpatialRef() : nullptr;
        OGRwkbGeometryType gt = g ? g->GetType() : wkbUnknown;
#else
    OGRLayer *ICreateLayer(const char *name, const OGRSpatialReference *srs, OGRwkbGeometryType gt, char **) override {
#endif
        SetCrs(srs);
        m_layers.push_back(std::make_unique<DwgWriteLayer>(this, name, gt, srs));
        return m_layers.back().get();
    }

  private:
    std::string m_path;
    std::string m_version;
    DwgWr *m_wr;
    bool m_written = false;
    bool m_crs_set = false;
    std::vector<std::unique_ptr<DwgWriteLayer>> m_layers;
};

// The index of the field called `name` (any case), or -1.
int FieldIndex(const OGRFeatureDefn *d, const char *name) { return d->GetFieldIndex(name); }

OGRErr DwgWriteLayer::ICreateFeature(OGRFeature *f) {
    const OGRGeometry *g = f->GetGeometryRef();
    if (!g || g->IsEmpty()) return OGRERR_NONE;  // nothing to draw
    std::unique_ptr<OGRGeometry> lin(g->getLinearGeometry());  // arcs become segments
    if (!lin) return OGRERR_FAILURE;
    std::vector<uint8_t> wkb(lin->WkbSize());
    if (lin->exportToWkb(wkbNDR, wkb.data(), wkbVariantIso) != OGRERR_NONE) return OGRERR_FAILURE;

    auto str = [&](const char *n) -> const char * {
        int i = FieldIndex(m_defn, n);
        return i >= 0 && f->IsFieldSetAndNotNull(i) ? f->GetFieldAsString(i) : nullptr;
    };
    auto real = [&](const char *n) {
        int i = FieldIndex(m_defn, n);
        return i >= 0 && f->IsFieldSetAndNotNull(i) ? f->GetFieldAsDouble(i) : 0.0;
    };
    const char *layer = str("Layer");
    if (!layer || !*layer) layer = m_defn->GetName();
    uint32_t color = 0xFFFFFFFFu;
    if (const char *c = str("Color")) {
        unsigned rgb = 0;
        if (c[0] == '#' && strlen(c) == 7 && sscanf(c + 1, "%6x", &rgb) == 1) color = rgb;
    }
    const char *text = str("Text");
    if (!m_owner->Add(layer, color, text, real("Height"), real("Rotation"), wkb.data(), wkb.size())) {
        return OGRERR_FAILURE;
    }
    f->SetFID(m_next++);
    return OGRERR_NONE;
}

GDALDataset *Create(const char *name, int nx, int ny, int nbands, GDALDataType, DWG_OPTIONS options) {
    if (nx != 0 || ny != 0 || nbands != 0) {
        CPLError(CE_Failure, CPLE_NotSupported, "DWGLIB: only vector output is supported");
        return nullptr;
    }
    if (!HasExt(name, "dwg") && !HasExt(name, "dxf")) {
        CPLError(CE_Failure, CPLE_AppDefined, "DWGLIB: the output name must end in .dwg or .dxf");
        return nullptr;
    }
    const char *version = CSLFetchNameValue(options, "VERSION");
    return new DwgWriteDataset(name, version);
}

}  // namespace

// GDAL >= 3.13 looks the entry point up by the plugin's file name
// (gdal_DWGLIB.so -> GDALRegister_DWGLIB); older releases use GDALRegisterMe.
extern "C" void GDALRegister_DWGLIB();
extern "C" void GDALRegisterMe() { GDALRegister_DWGLIB(); }

extern "C" void GDALRegister_DWGLIB() {
    if (GDALGetDriverByName(DRIVER_NAME)) return;
    auto *d = new GDALDriver();
    d->SetDescription(DRIVER_NAME);
    d->SetMetadataItem(GDAL_DCAP_VECTOR, "YES");
    d->SetMetadataItem(GDAL_DMD_LONGNAME, "AutoCAD DWG/DXF (dwg library)");
    d->SetMetadataItem(GDAL_DMD_EXTENSIONS, "dwg dxf");
    d->SetMetadataItem(GDAL_DMD_OPENOPTIONLIST,
                       "<OpenOptionList>"
                       "  <Option name='CRS' type='string' description='Coordinate system of the drawing, "
                       "for example EPSG:32639 (DWG files do not carry one)'/>"
                       "</OpenOptionList>");
    d->SetMetadataItem(GDAL_DCAP_CREATE_LAYER, "YES");
    d->SetMetadataItem(GDAL_DCAP_Z_GEOMETRIES, "YES");
    d->SetMetadataItem(GDAL_DCAP_CREATE_FIELD, "YES");
    d->SetMetadataItem(GDAL_DMD_CREATIONFIELDDATATYPES, "Integer Integer64 Real String");
    d->SetMetadataItem(GDAL_DMD_CREATIONOPTIONLIST,
                       "<CreationOptionList>"
                       "  <Option name='VERSION' type='string-select' default='R2000' "
                       "description='Version of the file (a .dxf file takes the same). The coordinate system is stored from R2010 (default then)'>"
                       "    <Value>R13</Value><Value>R14</Value><Value>R2000</Value><Value>R2004</Value>"
                       "    <Value>R2007</Value><Value>R2010</Value><Value>R2013</Value><Value>R2018</Value>"
                       "  </Option>"
                       "</CreationOptionList>");
    d->pfnCreate = Create;
    d->pfnOpen = Open;
    d->pfnIdentify = Identify;
    GetGDALDriverManager()->RegisterDriver(d);
}
