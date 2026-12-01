/* C interface of crates/dwg-gdal (static library libdwg_gdal.a). */
#ifndef DWG_GDAL_H
#define DWG_GDAL_H
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct DwgDs DwgDs;

typedef struct {
    uint64_t handle;
    uint32_t color; /* 0xRRGGBB, or 0xFFFFFFFF: the layer's colour */
    const char *layer;
    const char *type_name;
    const char *text; /* NULL unless the feature is text */
    double height;
    double rotation; /* degrees */
    const uint8_t *wkb;
    size_t wkb_len;
} DwgFeature;

/* NULL on failure, the reason in err. */
DwgDs *dwg_ds_open(const char *path, char *err, size_t err_len);
/* The same for a file in memory (len bytes at data, not kept): the driver
 * reads through VSI and hands the bytes over. */
DwgDs *dwg_ds_open_mem(const uint8_t *data, size_t len, char *err, size_t err_len);
void dwg_ds_close(DwgDs *ds);
size_t dwg_ds_count(const DwgDs *ds);
/* 1 and fills out, or 0. Pointers stay valid until dwg_ds_close. */
int dwg_ds_feature(const DwgDs *ds, size_t i, DwgFeature *out);

/* The EPSG code of the drawing's coordinate system (GEODATA), 0 for none. */
uint32_t dwg_ds_epsg(const DwgDs *ds);

/* Writing: collect features, then save them as DXF (path ends in .dxf) or DWG. */
typedef struct DwgWr DwgWr;

DwgWr *dwg_wr_new(void);
void dwg_wr_free(DwgWr *wr);
/* layer may be NULL; color is 0xRRGGBB or 0xFFFFFFFF (the layer's); text is
 * NULL unless the feature is text; wkb is ISO or EWKB well-known binary.
 * 1 on success, else 0 with the reason in err. */
int dwg_wr_add(DwgWr *wr, const char *layer, uint32_t color, const char *text,
               double height, double rotation, const uint8_t *wkb, size_t wkb_len,
               char *err, size_t err_len);
/* Sets the coordinate system stored in the file (R2010 and later). units is
 * AutoCAD's unit code: 6 metres, 2 feet, 0 none. */
void dwg_wr_set_crs(DwgWr *wr, uint32_t epsg, const char *name, int geographic, int units);
/* version: "R2000", "R2018", ... or NULL (R2000; R2010 with a coordinate
 * system). 1 on success, 2 on success without the coordinate system (version
 * older than R2010), else 0. */
int dwg_wr_finish(const DwgWr *wr, const char *path, const char *version,
                  char *err, size_t err_len);
/* dwg_wr_finish into memory: DXF when dxf is non-zero, else DWG. On success
 * (1 or 2, as above) *out and *out_len hold the file, released with
 * dwg_buf_free; else 0, *out NULL, the reason in err. */
int dwg_wr_finish_mem(const DwgWr *wr, int dxf, const char *version,
                      uint8_t **out, size_t *out_len, char *err, size_t err_len);
void dwg_buf_free(uint8_t *buf, size_t len);

#ifdef __cplusplus
}
#endif
#endif
