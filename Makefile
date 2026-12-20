## SPDX-License-Identifier: MIT OR Apache-2.0
##
## Copyright (c) 2018-2023 Andre Richter <andre.o.richter@gmail.com>
## Modified for HOS; based on Rust Raspberry Pi OS Tutorials.
## Copyright (c) 2018-2023 Andre Richter <andre.o.richter@gmail.com>
## Copyright (c) 2025 Bryan Maynard <bsgbryan@gmail.com>
## Modified for HOS; based on Rust Raspberry Pi OS Tutorials.

include ./tools/docker.mk
include ./tools/format.mk
include ./tools/operating_system.mk

##--------------------------------------------------------------------------------------------------
## Optional, user-provided configuration values
##--------------------------------------------------------------------------------------------------

# Default to the RPi3.
BSP ?= rpi3

# Default to a macOS serial device name
# (because that's what I'm using for development currently)
DEV_SERIAL ?= /dev/tty.usbserial-0001
# Default to a serial device name that is common in Linux; if you're using Linux,
# comment out the line above and uncomment this
# DEV_SERIAL ?= /dev/ttyUSB0

##--------------------------------------------------------------------------------------------------
## BSP-specific configuration values
##--------------------------------------------------------------------------------------------------
QEMU_MISSING_STRING = "This board is not yet supported for QEMU."

ifeq ($(BSP),rpi3)
    TARGET            = aarch64-unknown-none-softfloat
    KERNEL_BIN        = kernel8.img
    QEMU_BINARY       = qemu-system-aarch64
    QEMU_MACHINE_TYPE = raspi3
    TEST_MACHINE      = raspi3b
    QEMU_RELEASE_ARGS = -serial stdio -display none
    OBJDUMP_BINARY    = aarch64-none-elf-objdump
    NM_BINARY         = aarch64-none-elf-nm
    READELF_BINARY    = aarch64-none-elf-readelf
    OPENOCD_ARG       = -f /openocd/tcl/interface/ftdi/olimex-arm-usb-tiny-h.cfg -f /openocd/rpi3.cfg
    JTAG_BOOT_IMAGE   = ../X1_JTAG_boot/jtag_boot_rpi3.img
    LD_SCRIPT_PATH    = $(shell pwd)/src/bsp/raspberrypi
    RUSTC_MISC_ARGS   = -C target-cpu=cortex-a53
else ifeq ($(BSP),rpi4)
    TARGET            = aarch64-unknown-none-softfloat
    KERNEL_BIN        = kernel8.img
    QEMU_BINARY       = qemu-system-aarch64
    QEMU_MACHINE_TYPE =
    TEST_MACHINE      = raspi4b
    QEMU_RELEASE_ARGS = -serial stdio -display none
    OBJDUMP_BINARY    = aarch64-none-elf-objdump
    NM_BINARY         = aarch64-none-elf-nm
    READELF_BINARY    = aarch64-none-elf-readelf
    OPENOCD_ARG       = -f /openocd/tcl/interface/ftdi/olimex-arm-usb-tiny-h.cfg -f /openocd/rpi4.cfg
    JTAG_BOOT_IMAGE   = ../X1_JTAG_boot/jtag_boot_rpi4.img
    LD_SCRIPT_PATH    = $(shell pwd)/src/bsp/raspberrypi
    RUSTC_MISC_ARGS   = -C target-cpu=cortex-a72
endif

# Export for build.rs.
export LD_SCRIPT_PATH

##--------------------------------------------------------------------------------------------------
## Targets and Prerequisites
##--------------------------------------------------------------------------------------------------
KERNEL_LINKER_SCRIPT = kernel.ld

KERNEL_ELF      = target/$(TARGET)/release/kernel

##--------------------------------------------------------------------------------------------------
## Command building blocks
##--------------------------------------------------------------------------------------------------
RUSTFLAGS = $(RUSTC_MISC_ARGS)                   \
    -C link-arg=--library-path=$(LD_SCRIPT_PATH) \
    -C link-arg=--script=$(KERNEL_LINKER_SCRIPT)

RUSTFLAGS_PEDANTIC = $(RUSTFLAGS) \
    -D warnings                   \
    -D missing_docs

FEATURES      = --features bsp_$(BSP)
COMPILER_ARGS = --target=$(TARGET) \
    $(FEATURES)                    \
    --release

RUSTC_CMD   = cargo rustc $(COMPILER_ARGS)
DOC_CMD     = cargo doc $(COMPILER_ARGS)
CLIPPY_CMD  = cargo clippy $(COMPILER_ARGS)
OBJCOPY_CMD = rust-objcopy \
    --strip-all            \
    -O binary

EXEC_QEMU          = $(QEMU_BINARY) -M $(QEMU_MACHINE_TYPE)
EXEC_MINIPUSH      = ruby ./tools/serial/minipush.rb

##------------------------------------------------------------------------------
## Dockerization
##------------------------------------------------------------------------------
DOCKER_CMD            = docker run -t --rm -v $(shell pwd):/work/tutorial -w /work/tutorial
DOCKER_CMD_INTERACT   = $(DOCKER_CMD) -i
DOCKER_ARG_DIR_COMMON = -v $(shell pwd)/tools:/work/common
DOCKER_ARG_DIR_JTAG   = -v $(shell pwd)/../X1_JTAG_boot:/work/X1_JTAG_boot
DOCKER_ARG_DEV        = --privileged -v /dev:/dev
DOCKER_ARG_NET        = --network host

# DOCKER_IMAGE defined in include file (see top of this file).
DOCKER_QEMU  = $(DOCKER_CMD_INTERACT) $(DOCKER_IMAGE)
DOCKER_TOOLS = $(DOCKER_CMD) $(DOCKER_IMAGE)
DOCKER_GDB 	 = $(DOCKER_CMD_INTERACT) $(DOCKER_ARG_NET) $(DOCKER_IMAGE)

# Dockerize commands, which require USB device passthrough - only on Linux
ifeq ($(shell uname -s),Linux)
	DOCKER_CMD_DEV   = $(DOCKER_CMD_INTERACT) $(DOCKER_ARG_DEV)
	DOCKER_CHAINBOOT = $(DOCKER_CMD_DEV) $(DOCKER_ARG_DIR_COMMON) $(DOCKER_IMAGE)
	DOCKER_JTAGBOOT  = $(DOCKER_CMD_DEV) $(DOCKER_ARG_DIR_COMMON) $(DOCKER_ARG_DIR_JTAG) $(DOCKER_IMAGE)
	DOCKER_OPENOCD   = $(DOCKER_CMD_DEV) $(DOCKER_ARG_NET) $(DOCKER_IMAGE)
else
	DOCKER_OPENOCD   = echo "Not yet supported on non-Linux systems"; \#
endif

##--------------------------------------------------------------------------------------------------
## Targets
##--------------------------------------------------------------------------------------------------
.PHONY: all doc qemu chainboot clippy clean readelf objdump nm check

all: $(KERNEL_BIN)

##------------------------------------------------------------------------------
## Let Cargo track sources, linker script, features and flags. GNU Make 3.81
## (macOS) does not support reading Cargo dep-info via the file function.
##------------------------------------------------------------------------------
.PHONY: force_kernel_check
force_kernel_check:

$(KERNEL_ELF): force_kernel_check
	$(call color_header, "Compiling kernel ELF - $(BSP)")
	@RUSTFLAGS="$(RUSTFLAGS_PEDANTIC)" $(RUSTC_CMD)

##------------------------------------------------------------------------------
## Generate the stripped kernel binary
##------------------------------------------------------------------------------
# Switching BSPs can restore a cached ELF older than the other board's image.
$(KERNEL_BIN): $(KERNEL_ELF) force_kernel_check
	$(call color_header, "Generating stripped binary")
	@$(OBJCOPY_CMD) $(KERNEL_ELF) $(KERNEL_BIN)
	$(call color_progress_prefix, "Name")
	@echo $(KERNEL_BIN)
	$(call color_progress_prefix, "Size")
	$(call disk_usage_KiB, $(KERNEL_BIN))

##------------------------------------------------------------------------------
## Generate the documentation
##------------------------------------------------------------------------------
doc:
	$(call color_header, "Generating docs")
	@$(DOC_CMD) --document-private-items --open

##------------------------------------------------------------------------------
## Run the kernel in QEMU
##------------------------------------------------------------------------------
ifeq ($(QEMU_MACHINE_TYPE),) # QEMU is not supported for the board.

qemu:
	$(call color_header, "$(QEMU_MISSING_STRING)")

else # QEMU is supported.

qemu: $(KERNEL_BIN)
	$(call color_header, "Launching QEMU")
	@$(DOCKER_QEMU) $(EXEC_QEMU) $(QEMU_RELEASE_ARGS) -kernel $(KERNEL_BIN)
endif

##------------------------------------------------------------------------------
## Push the kernel to the real hardware target
##------------------------------------------------------------------------------
chainboot: $(KERNEL_BIN)
	@$(DOCKER_CHAINBOOT) $(EXEC_MINIPUSH) $(DEV_SERIAL) $(KERNEL_BIN)

##------------------------------------------------------------------------------
## Run clippy
##------------------------------------------------------------------------------
clippy:
	@RUSTFLAGS="$(RUSTFLAGS_PEDANTIC)" $(CLIPPY_CMD)

##------------------------------------------------------------------------------
## Clean
##------------------------------------------------------------------------------
clean:
	rm -rf target $(KERNEL_BIN)

##------------------------------------------------------------------------------
## Run readelf
##------------------------------------------------------------------------------
readelf: $(KERNEL_ELF)
	$(call color_header, "Launching readelf")
	@$(DOCKER_TOOLS) $(READELF_BINARY) --headers $(KERNEL_ELF)

##------------------------------------------------------------------------------
## Run objdump
##------------------------------------------------------------------------------
objdump: $(KERNEL_ELF)
	$(call color_header, "Launching objdump")
	@$(DOCKER_TOOLS) $(OBJDUMP_BINARY) --disassemble --demangle \
                --section .text   \
                --section .rodata \
                $(KERNEL_ELF) | rustfilt

##------------------------------------------------------------------------------
## Run nm
##------------------------------------------------------------------------------
nm: $(KERNEL_ELF)
	$(call color_header, "Launching nm")
	@$(DOCKER_TOOLS) $(NM_BINARY) --demangle --print-size $(KERNEL_ELF) | sort | rustfilt

##------------------------------------------------------------------------------
## Testing targets
##------------------------------------------------------------------------------
.PHONY: test test_unit test_diagnostics test_boot test_exceptions test_timers test_scheduler test_memory test_smp test_channels test_io

test: test_unit test_diagnostics test_boot test_exceptions test_timers test_scheduler test_memory test_smp test_channels test_io

test_diagnostics:
	@python3 tests/bsp_diagnostics.py -v

test_unit:
	@mkdir -p target
	@rustc --edition=2024 -D warnings --test tests/unit.rs -o target/unit-tests
	@target/unit-tests
	@rustc --edition=2024 -D warnings --test tests/register_io.rs --cfg 'feature="bsp_$(BSP)"' -o target/register-io-$(BSP)
	@target/register-io-$(BSP)
	@rustc --edition=2024 -D warnings --test tests/descriptors.rs -o target/descriptors
	@target/descriptors
	@rustc --edition=2024 -D warnings --test tests/status.rs -o target/status-tests
	@target/status-tests
	@rustc --edition=2024 -D warnings --test tests/controls.rs -o target/control-tests
	@target/control-tests

.PHONY: test_entry
test: test_entry
test_entry: test_boot test_exceptions
	@python3 tests/boot_entry.py $(BSP) $(QEMU_BINARY)

test_boot: $(KERNEL_BIN)
	@python3 tests/boot.py $(QEMU_BINARY) $(TEST_MACHINE) $(KERNEL_BIN) normal

IO_DIR = target/io-test/$(BSP)
test_io:
	@RUSTFLAGS="$(RUSTFLAGS_PEDANTIC)" $(RUSTC_CMD) --target-dir $(IO_DIR) --features io_test
	@$(OBJCOPY_CMD) $(IO_DIR)/$(TARGET)/release/kernel $(IO_DIR)/kernel8.img
	@python3 tests/boot.py $(QEMU_BINARY) $(TEST_MACHINE) $(IO_DIR)/kernel8.img io

CHANNEL_DIR = target/channel-test/$(BSP)
test_channels:
	@RUSTFLAGS="$(RUSTFLAGS_PEDANTIC)" $(RUSTC_CMD) --target-dir $(CHANNEL_DIR) --features channel_test
	@$(OBJCOPY_CMD) $(CHANNEL_DIR)/$(TARGET)/release/kernel $(CHANNEL_DIR)/kernel8.img
	@python3 tests/boot.py $(QEMU_BINARY) $(TEST_MACHINE) $(CHANNEL_DIR)/kernel8.img channels

SMP_DIR = target/smp-test/$(BSP)
test_smp:
	@RUSTFLAGS="$(RUSTFLAGS_PEDANTIC)" $(RUSTC_CMD) --target-dir $(SMP_DIR) --features smp_test
	@$(OBJCOPY_CMD) $(SMP_DIR)/$(TARGET)/release/kernel $(SMP_DIR)/kernel8.img
	@python3 tests/boot.py $(QEMU_BINARY) $(TEST_MACHINE) $(SMP_DIR)/kernel8.img smp

MEMORY_DIR = target/memory-test/$(BSP)
test_memory:
	@RUSTFLAGS="$(RUSTFLAGS_PEDANTIC)" $(RUSTC_CMD) --target-dir $(MEMORY_DIR) --features memory_test
	@$(OBJCOPY_CMD) $(MEMORY_DIR)/$(TARGET)/release/kernel $(MEMORY_DIR)/kernel8.img
	@dtc -I dts -O dtb -o $(MEMORY_DIR)/memory.dtb tests/memory.dts
	@python3 tests/boot.py $(QEMU_BINARY) $(TEST_MACHINE) $(MEMORY_DIR)/kernel8.img memory
	@python3 tests/boot.py $(QEMU_BINARY) $(TEST_MACHINE) $(MEMORY_DIR)/kernel8.img fallback

# Test tasks use the real dispatcher without adding wakeups to the deployable image.
SCHEDULER_DIR = target/scheduler-test/$(BSP)
test_scheduler:
	@RUSTFLAGS="$(RUSTFLAGS_PEDANTIC)" $(RUSTC_CMD) --target-dir $(SCHEDULER_DIR) --features scheduler_test
	@$(OBJCOPY_CMD) $(SCHEDULER_DIR)/$(TARGET)/release/kernel $(SCHEDULER_DIR)/kernel8.img
	@python3 tests/boot.py $(QEMU_BINARY) $(TEST_MACHINE) $(SCHEDULER_DIR)/kernel8.img scheduler

# Keep timed waits and the UART handshake out of normal boot.
TIMER_DIR = target/timer-test/$(BSP)
test_timers:
	@RUSTFLAGS="$(RUSTFLAGS_PEDANTIC)" $(RUSTC_CMD) --target-dir $(TIMER_DIR) --features timer_test
	@$(OBJCOPY_CMD) $(TIMER_DIR)/$(TARGET)/release/kernel $(TIMER_DIR)/kernel8.img
	@python3 tests/boot.py $(QEMU_BINARY) $(TEST_MACHINE) $(TIMER_DIR)/kernel8.img timers

# Never overwrite the deployable ELF or image with deliberate data aborts.
FAULT_DIR = target/exception-test/$(BSP)
test_exceptions:
	@RUSTFLAGS="$(RUSTFLAGS_PEDANTIC)" $(RUSTC_CMD) --target-dir $(FAULT_DIR) --features exception_test
	@$(OBJCOPY_CMD) $(FAULT_DIR)/$(TARGET)/release/kernel $(FAULT_DIR)/kernel8.img
	@python3 tests/boot.py $(QEMU_BINARY) $(TEST_MACHINE) $(FAULT_DIR)/kernel8.img faults

##------------------------------------------------------------------------------
## Debugging targets
##------------------------------------------------------------------------------
.PHONY: jtagboot openocd gdb gdb-opt0

##------------------------------------------------------------------------------
## Push the JTAG boot image to the real hardware
##------------------------------------------------------------------------------
jtagboot:
	@$(DOCKER_JTAGBOOT) $(EXEC_MINIPUSH) $(DEV_SERIAL) $(JTAG_BOOT_IMAGE)

##------------------------------------------------------------------------------
## Start OpenOCD session
##------------------------------------------------------------------------------
openocd:
	$(call color_header, "Launching OpenOCD")
	@$(DOCKER_OPENOCD) openocd $(OPENOCD_ARG)

##------------------------------------------------------------------------------
## Start GDB session
##------------------------------------------------------------------------------
gdb: RUSTC_MISC_ARGS += debuginfo=2
gdb-opt0: RUSTC_MISC_ARGS += -C debuginfo=2 -C opt-level=0
gdb gdb-opt0: $(KERNEL_ELF)
	$(call color_header, "Launching GDB")
	@$(DOCKER_GDB) gdb-multiarch -q $(KERNEL_ELF)
