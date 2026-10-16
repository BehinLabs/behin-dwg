# Builds the GDAL driver plugin gdal_DWGLIB.so against the installed GDAL.
#
#   make              (builds the Rust library in release mode first)
#   GDAL_DRIVER_PATH=$PWD ogrinfo -ro drawing.dwg
#
# Needs GDAL's headers and g++. Rebuild it for each GDAL release: a plugin
# must be built against the GDAL it runs in.

CARGO_TARGET ?= ../target
LIB = $(CARGO_TARGET)/release/libdwg_gdal.a
CXXFLAGS ?= -O2
GDAL_CFLAGS := $(shell gdal-config --cflags)

gdal_DWGLIB.so: ogr_dwglib.cpp dwg_gdal.h $(LIB)
	g++ -std=c++17 $(CXXFLAGS) -fPIC -shared -Wall $(GDAL_CFLAGS) ogr_dwglib.cpp $(LIB) \
		-lgdal -lpthread -ldl -lm -o $@

$(LIB): FORCE
	cargo build --release -p dwg-gdal

FORCE:

clean:
	rm -f gdal_DWGLIB.so

.PHONY: clean FORCE
