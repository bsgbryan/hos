# SPDX-License-Identifier: MIT OR Apache-2.0
# Copyright (c) 2018-2023 Andre Richter <andre.o.richter@gmail.com>
# Copyright (c) 2025 Bryan Maynard <bsgbryan@gmail.com>
# HOS native build, replacing the Rust Raspberry Pi OS Tutorials build rules.

BSP ?= rpi3
ifeq ($(BSP),rpi3)
cpu := cortex-a53
machine := raspi3b
else ifeq ($(BSP),rpi4)
cpu := cortex-a72
machine := raspi4b
else
$(error BSP must be rpi3 or rpi4)
endif

QEMU_BINARY ?= qemu-system-aarch64
READELF_BINARY ?= rust-readobj
OBJDUMP_BINARY ?= rust-objdump
NM_BINARY ?= rust-nm
GDB ?= gdb-multiarch
OPENOCD_ARG ?= -f interface/ftdi/olimex-arm-usb-tiny-h.cfg -f $(BSP).cfg
JTAG_BOOT_IMAGE ?= ../X1_JTAG_boot/jtag_boot_$(BSP).img
DEV_SERIAL ?= $(if $(filter Darwin,$(shell uname -s)),/dev/cu.usbserial-0001,/dev/ttyUSB0)

target := aarch64-unknown-none-softfloat
elf := $(target)/release/kernel
args := --locked --release --target $(target) --features bsp_$(BSP)
flags := -C target-cpu=$(cpu) -D warnings -D missing_docs
build = RUSTFLAGS="$(flags)" cargo build $(args)
image := rust-objcopy --strip-all -O binary

.PHONY: all kernel clean doc clippy check qemu chainboot miniterm jtagboot openocd gdb gdb-opt0 readelf objdump nm
all: kernel8.img

# Cargo tracks inputs. Re-extract even when switching to an older cached BSP.
kernel:
	$(build) --target-dir target

kernel8.img: kernel
	$(image) target/$(elf) $@
	@wc -c $@

clean:
	rm -rf target kernel8.img

doc:
	cargo doc $(args) --document-private-items --open

check clippy:
	RUSTFLAGS="$(flags)" cargo $@ $(args)

# rust-analyzer needs Cargo JSON from both targets. A single --all-targets
# invocation would try to compile the host test harnesses without std.
.PHONY: editor_check editor_kernel editor_host
editor_check: editor_kernel editor_host
editor_kernel:
	@RUSTFLAGS="$(flags)" cargo check --locked --target $(target) --features bsp_$(BSP) --bin kernel --message-format=json
editor_host:
	@RUSTFLAGS="-D warnings -D linker-messages" cargo check --locked -p hos-host-tests --target host-tuple --tests --features bsp_$(BSP) --message-format=json

qemu: kernel8.img
	$(QEMU_BINARY) -M $(machine) -serial stdio -display none -kernel $<

chainboot: kernel8.img
	python3 tools/uart.py "$(DEV_SERIAL)" $<

miniterm:
	python3 tools/uart.py "$(DEV_SERIAL)"

jtagboot:
	python3 tools/uart.py "$(DEV_SERIAL)" "$(JTAG_BOOT_IMAGE)"

openocd:
	openocd $(OPENOCD_ARG)

gdb gdb-opt0: flags += -C debuginfo=2
gdb-opt0: flags += -C opt-level=0
gdb gdb-opt0:
	$(build) --target-dir target/$@/$(BSP)
	$(GDB) -q target/$@/$(BSP)/$(elf)

readelf: kernel
	$(READELF_BINARY) --headers target/$(elf)
objdump: kernel
	$(OBJDUMP_BINARY) --disassemble --demangle --section=.entry --section=.vectors --section=.text --section=.rodata target/$(elf)
nm: kernel
	$(NM_BINARY) --demangle --print-size --numeric-sort target/$(elf)

host := unit register_io descriptors status controls checkpoint
boots := test_exceptions test_timers test_scheduler test_memory test_smp test_channels test_io test_block test_fs test_ecs test_sim
.PHONY: test test_tools test_unit test_diagnostics test_boot $(boots) $(host)
test: test_tools test_unit test_diagnostics test_boot test_handoff test_frame_trial test_frame_stress test_uart_trial $(boots) test_entry test_graphics test_adventure test_explorer test_workshop test_desktop

.PHONY: test_uart_trial
test_uart_trial: scenario := uart_trial
test_uart_trial:
	$(build) --target-dir $(out) --features uart_trial
	$(image) $(out)/$(elf) $(out)/kernel8.img
	$(boot) $(out)/kernel8.img uart_trial

.PHONY: test_handoff
test_handoff: scenario := handoff
test_handoff:
	$(build) --target-dir $(out) --features handoff
	$(image) $(out)/$(elf) $(out)/kernel8.img
	dtc -I dts -O dtb -o $(out)/memory.dtb tests/memory.dts
	$(boot) $(out)/kernel8.img handoff
	$(boot) $(out)/kernel8.img handoff_bad
	fdtput -t x -p $(out)/memory.dtb /reserved-memory/linux,cma size 0 4000000
	fdtput -t s $(out)/memory.dtb /reserved-memory/linux,cma compatible shared-dma-pool
	fdtput $(out)/memory.dtb /reserved-memory/linux,cma reusable
	fdtput $(out)/memory.dtb /reserved-memory/linux,cma linux,cma-default
	fdtput -t x $(out)/memory.dtb /reserved-memory/linux,cma phandle 7
	fdtput -t x -p $(out)/memory.dtb /consumer memory-region 7
	$(boot) $(out)/kernel8.img handoff_pool

.PHONY: test_frame_trial
test_frame_trial: scenario := frame_trial
test_frame_trial:
	$(build) --target-dir $(out) --features frame_trial
	$(image) $(out)/$(elf) $(out)/kernel8.img
	$(boot) $(out)/kernel8.img frame_trial
	$(boot) $(out)/kernel8.img frame_consumer
	$(boot) $(out)/kernel8.img frame_fragmented
	$(boot) $(out)/kernel8.img frame_tags

.PHONY: test_frame_stress
test_frame_stress: scenario := frame_stress
test_frame_stress: flags += -C opt-level=s
test_frame_stress:
	$(build) --target-dir $(out) --no-default-features --features frame_stress
	$(image) $(out)/$(elf) $(out)/kernel8.img
	$(boot) $(out)/kernel8.img frame_stress
	$(boot) $(out)/kernel8.img frame_stress_bad

.PHONY: test_entry
test_entry: test_boot test_exceptions
	python3 tests/boot_entry.py $(BSP) $(QEMU_BINARY)

.PHONY: prepare_firmware sd_image sd_handoff sd_uart_trial sd_frame_trial sd_frame_stress test_sd_image test_sd_boot test_sd_diagnostics
.PHONY: check_sd_board
check_sd_board:
	@test "$(BSP)" = rpi3 || { echo 'SD development image requires BSP=rpi3 (3B+ only)' >&2; exit 1; }

prepare_firmware sd_image sd_handoff sd_uart_trial sd_frame_trial sd_frame_stress: check_sd_board
	python3 -B tools/sd_image.py $@

test_sd_boot test_sd_diagnostics: check_sd_board
	QEMU_BINARY="$(QEMU_BINARY)" python3 -B tests/sd_image_test.py $(if $(filter test_sd_boot,$@),--integration,--diagnostics)

test_sd_image:
	python3 -B tests/sd_image_test.py -v

# Never include a live serial writer in the unattended test graph.
.PHONY: test_hardware
test_hardware: export HOS_SERIAL := $(DEV_SERIAL)
test_hardware:
	@test "$(BSP)" = rpi3 || { echo 'Physical echo requires BSP=rpi3' >&2; exit 1; }
	python3 -B tools/hardware.py

test_tools: test_sd_image
	python3 -B tools/test_uart.py -v
	python3 -B tests/kenney_test.py -v
	python3 -B tests/library_disk_test.py -v

.PHONY: test_licensing
test_licensing:
	python3 -B tests/licensing.py -v

test_diagnostics: test_licensing
	python3 tests/bsp_diagnostics.py -v

# Direct rustc harnesses must use the exact Git checkout Cargo locked.
legion_src = $(shell python3 -B -c 'from sys import path; path.insert(0, "tests"); from bsp_diagnostics import legion_source; print(legion_source())')
.PHONY: test_legion legion_rlib
test_unit: test_legion $(host)
test_legion:
	@mkdir -p target
	rustc --edition=2024 -D warnings -D linker-messages --test "$(legion_src)" -o target/legion-tests
	@target/legion-tests

legion_rlib:
	@mkdir -p target
	rustc --edition=2024 -D warnings -D missing_docs --crate-name legion --crate-type rlib "$(legion_src)" -o target/liblegion.rlib

unit: legion_rlib
unit: externs := --extern legion=target/liblegion.rlib
register_io: board_cfg := --cfg 'feature="bsp_$(BSP)"'
# linker-messages is exempt from -D warnings; reject host linker warnings too.
$(host):
	@mkdir -p target
	rustc --edition=2024 -D warnings -D linker-messages --test tests/$@.rs $(externs) $(board_cfg) -o target/$@-$(BSP)
	@target/$@-$(BSP)

boot := python3 tests/boot.py $(QEMU_BINARY) $(machine)
test_boot: kernel8.img
	$(boot) $< normal

# Each test feature has its own Cargo artifacts and never replaces kernel8.img.
test_exceptions: scenario := exception
test_timers: scenario := timer
test_scheduler: scenario := scheduler
test_memory: scenario := memory
test_smp: scenario := smp
test_channels: scenario := channel
test_io: scenario := io
test_block: scenario := block
test_fs: scenario := fs
test_ecs: scenario := ecs
test_sim: scenario := sim
test_sim: boot := python3 tests/sim_boot.py $(QEMU_BINARY) $(machine)
test_sim: mode :=
test_fs: boot := python3 tests/fs_boot.py $(QEMU_BINARY) $(machine)
test_fs: mode :=

adventure_out := target/adventure/$(BSP)
graphics_out := target/graphics/$(BSP)
quest_disk := saves/$(BSP)/quest.img
.PHONY: adventure_image adventure test_adventure graphics_image graphics test_graphics
.PHONY: explorer_image explorer test_explorer
.PHONY: workshop workshop_image test_workshop
.PHONY: desktop desktop_image test_desktop
display_images := adventure_image graphics_image explorer_image workshop_image desktop_image
$(display_images): mode = $(patsubst %_image,%,$@)
$(display_images): display_out = target/$(mode)/$(BSP)
graphics_image: display_args = -p hos --features graphics
desktop_image: display_args = -p hos --features desktop
graphics_image desktop_image: display_bin = kernel
adventure_image explorer_image: display_args = -p hos-$(mode)
adventure_image explorer_image: display_bin = hos-$(mode)
workshop_image: display_args = -p hos-explorer --features writable
workshop_image: display_bin = hos-explorer
$(display_images):
	python3 tools/kenney.py --check
	$(build) --target-dir $(display_out) $(display_args)
	$(image) $(display_out)/$(target)/release/$(display_bin) $(display_out)/kernel8.img
	cp assets/kenney_micro-roguelike/License.txt $(display_out)/Kenney-CC0.txt

$(quest_disk):
	@mkdir -p saves/$(BSP)
	python3 tools/quest_disk.py $@

adventure: adventure_image $(quest_disk)
	$(QEMU_BINARY) -M $(machine) -serial stdio -kernel $(adventure_out)/kernel8.img -drive if=sd,format=raw,file=$(quest_disk)

test_adventure: adventure_image
	python3 -B tests/adventure_boot.py $(QEMU_BINARY) $(machine) $(adventure_out)/kernel8.img

explorer_out := target/explorer/$(BSP)
ifndef LIBRARY
LIBRARY := $(explorer_out)/library.img
explorer: $(explorer_out)/library.img
$(explorer_out)/library.img:
	@mkdir -p $(explorer_out)
	python3 tools/library_disk.py $@
endif

# The SD model refuses read-only drives. Redirect any writes to a temporary
# overlay and escape commas so an image path cannot set extra drive options.
comma := ,
explorer: explorer_image
	$(QEMU_BINARY) -M $(machine) -serial stdio -kernel $(explorer_out)/kernel8.img -drive "if=sd,format=raw,snapshot=on,file=$(subst $(comma),$(comma)$(comma),$(LIBRARY))"

desktop_disk := saves/$(BSP)/village.img
$(desktop_disk):
	@mkdir -p saves/$(BSP)
	python3 tools/library_disk.py --desktop $@

desktop: desktop_image $(desktop_disk)
	$(QEMU_BINARY) -M $(machine) -serial stdio -kernel target/desktop/$(BSP)/kernel8.img -drive if=sd,format=raw,file=$(desktop_disk)

test_desktop: desktop_image
	python3 -B tests/explorer_boot.py $(QEMU_BINARY) $(machine) target/desktop/$(BSP)/kernel8.img desktop

workshop_disk := saves/$(BSP)/library.img
$(workshop_disk):
	@mkdir -p saves/$(BSP)
	python3 tools/library_disk.py $@

# Never redirect writable sessions to LIBRARY (which may be a user's original).
workshop: workshop_image $(workshop_disk)
	$(QEMU_BINARY) -M $(machine) -serial stdio -kernel target/workshop/$(BSP)/kernel8.img -drive if=sd,format=raw,file=$(workshop_disk)

test_workshop: workshop_image
	python3 -B tests/explorer_boot.py $(QEMU_BINARY) $(machine) target/workshop/$(BSP)/kernel8.img writable

test_explorer: explorer_image
	python3 -B tests/explorer_boot.py $(QEMU_BINARY) $(machine) $(explorer_out)/kernel8.img

graphics: graphics_image
	$(QEMU_BINARY) -M $(machine) -serial stdio -kernel $(graphics_out)/kernel8.img

test_graphics: graphics_image
	python3 tests/graphics_boot.py $(QEMU_BINARY) $(machine) $(graphics_out)/kernel8.img

.PHONY: sim
sim:
	$(build) --target-dir target/simulation/$(BSP) --features simulation
	$(image) target/simulation/$(BSP)/$(elf) target/simulation/$(BSP)/kernel8.img
	$(QEMU_BINARY) -M $(machine) -serial stdio -display none -kernel target/simulation/$(BSP)/kernel8.img

test_exceptions: mode := faults
mode = $(patsubst test_%,%,$@)
out = target/$(scenario)-test/$(BSP)
$(boots):
	$(build) --target-dir $(out) --features $(scenario)_test
	$(image) $(out)/$(elf) $(out)/kernel8.img
	$(if $(filter memory,$(scenario)),dtc -I dts -O dtb -o $(out)/memory.dtb tests/memory.dts)
	$(boot) $(out)/kernel8.img $(mode)
	$(if $(filter memory,$(scenario)),$(boot) $(out)/kernel8.img fallback)
	$(if $(filter block,$(scenario)),$(boot) $(out)/kernel8.img sdhc)
	$(if $(filter block,$(scenario)),$(boot) $(out)/kernel8.img no_media)
