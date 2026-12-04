LLVM_CONFIG ?= llvm-config
CXXFLAGS ?= -O2
.DELETE_ON_ERROR:
BUILD ?= ../../target/llvm-dcpu32
ifeq ($(shell $(LLVM_CONFIG) --version),23.1.6)
LLVM_BIN := $(shell $(LLVM_CONFIG) --bindir)
LLVM_INC := $(shell $(LLVM_CONFIG) --includedir)
else
$(error DCPU32 requires llvm-config from LLVM 23.1.6)
endif

GEN := $(addprefix $(BUILD)/DCPU32Gen,InstrInfo.inc RegisterInfo.inc SubtargetInfo.inc DAGISel.inc)
SRC := DCPU32TargetMachine.cpp DCPU32ISelLowering.cpp DCPU32ISelDAGToDAG.cpp DCPU32InstrInfo.cpp DCPU32RegisterInfo.cpp DCPU32FrameLowering.cpp DCPU32AsmPrinter.cpp AsmParser/DCPU32AsmParser.cpp MCTargetDesc/DCPU32MC.cpp
OBJ := $(patsubst %.cpp,$(BUILD)/%.o,$(SRC))
all: $(BUILD)/libDCPU32.so
$(BUILD):
	mkdir -p $@
define tblgen
$(BUILD)/DCPU32Gen$(1).inc: $$(wildcard *.td) | $(BUILD)
	$(LLVM_BIN)/llvm-tblgen -I $(LLVM_INC) -I . -gen-$(2) DCPU32.td -o $$@
endef
$(eval $(call tblgen,InstrInfo,instr-info))
$(eval $(call tblgen,RegisterInfo,register-info))
$(eval $(call tblgen,SubtargetInfo,subtarget))
$(eval $(call tblgen,DAGISel,dag-isel))
$(BUILD)/%.o: %.cpp $(GEN) Makefile
	mkdir -p $(@D)
	$(CXX) $(shell $(LLVM_CONFIG) --cxxflags) $(CXXFLAGS) -fPIC -I$(BUILD) -I. -MMD -MP -c $< -o $@
$(BUILD)/libDCPU32.so: $(OBJ)
	@set -e; temp="$@.$$$$.tmp"; trap 'rm -f -- "$$temp"' EXIT; \
	$(CXX) -shared -Wl,-z,defs -o "$$temp" $^ $(shell $(LLVM_CONFIG) --ldflags --link-shared --libs all --system-libs); \
	mv -- "$$temp" "$@"
-include $(OBJ:.o=.d)

.PHONY: all check
check: all
	cargo build --manifest-path ../../Cargo.toml --locked --release -p dcpu32 -p dcpu32-rust
	LLVM_CONFIG="$(LLVM_CONFIG)" DCPU32_PLUGIN="$(abspath $(BUILD))/libDCPU32.so" tests/check.sh
	LLVM_CONFIG="$(LLVM_CONFIG)" DCPU32_LLVM_PLUGIN="$(abspath $(BUILD))/libDCPU32.so" ../rustc-dcpu32/tests/abi/check.sh
	LLVM_CONFIG="$(LLVM_CONFIG)" DCPU32_LLVM_PLUGIN="$(abspath $(BUILD))/libDCPU32.so" python3 ../../scripts/check-rust-guest.py
	LLVM_CONFIG="$(LLVM_CONFIG)" python3 ../rustc-dcpu32/tests/check-guest-build.py
	LLVM_CONFIG="$(LLVM_CONFIG)" DCPU32_PLUGIN="$(abspath $(BUILD))/libDCPU32.so" python3 tests/abi/run.py
	LLVM_CONFIG="$(LLVM_CONFIG)" DCPU32_PLUGIN="$(abspath $(BUILD))/libDCPU32.so" python3 tests/machine/check.py
