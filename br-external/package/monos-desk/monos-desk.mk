################################################################################
#
# monos-desk – Desktop am Bildschirm der Box (Quelle: desk/ im Repo)
#
################################################################################

MONOS_DESK_VERSION = 0.1.0
MONOS_DESK_SITE = $(BR2_EXTERNAL_MONOS_PATH)/../desk
MONOS_DESK_SITE_METHOD = local
MONOS_DESK_LICENSE = MIT
MONOS_DESK_DEPENDENCIES = host-rustc
# Build-Ausgaben vom Entwickeln auf dem Host nicht mitkopieren
MONOS_DESK_OVERRIDE_SRCDIR_RSYNC_EXCLUSIONS = --exclude target

MONOS_DESK_TARGET_ENV = $(shell echo $(RUSTC_TARGET_NAME) | tr a-z- A-Z_)
MONOS_DESK_TARGET_CC_ENV = $(subst -,_,$(RUSTC_TARGET_NAME))

# Crates kommen aus dem Cargo.lock (--locked); Cache ausserhalb des Build-Ordners
define MONOS_DESK_BUILD_CMDS
	cd $(@D) && $(TARGET_MAKE_ENV) \
		CARGO_HOME=$(HOME)/.cargo-monos \
		CARGO_TARGET_$(MONOS_DESK_TARGET_ENV)_LINKER="$(TARGET_CC)" \
		CC_$(MONOS_DESK_TARGET_CC_ENV)="$(TARGET_CC)" \
		AR_$(MONOS_DESK_TARGET_CC_ENV)="$(TARGET_AR)" \
		$(HOST_DIR)/bin/cargo build --release --locked --target $(RUSTC_TARGET_NAME)
endef

define MONOS_DESK_INSTALL_TARGET_CMDS
	$(INSTALL) -D -m 0755 $(@D)/target/$(RUSTC_TARGET_NAME)/release/monos-desk $(TARGET_DIR)/usr/sbin/monos-desk
endef

$(eval $(generic-package))
