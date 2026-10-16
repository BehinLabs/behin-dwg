# `make` builds the plugin for the installed GDAL; see build.sh for the
# options (another GDAL version, a source tree, ...):
#
#   make                                  # ./build.sh
#   make GDAL_VERSION=3.10.3              # ./build.sh --gdal-version 3.10.3

all:
	./build.sh $(if $(GDAL_VERSION),--gdal-version $(GDAL_VERSION))

clean:
	./build.sh --clean

.PHONY: all clean
