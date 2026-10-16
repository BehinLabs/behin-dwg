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
void dwg_ds_close(DwgDs *ds);
size_t dwg_ds_count(const DwgDs *ds);
/* 1 and fills out, or 0. Pointers stay valid until dwg_ds_close. */
int dwg_ds_feature(const DwgDs *ds, size_t i, DwgFeature *out);

#ifdef __cplusplus
}
#endif
#endif
