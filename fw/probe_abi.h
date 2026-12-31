/* OpenRig Pedal Probe: what the app and the probe program exchange in the pedal's RAM.
 *
 * The app writes `probe_ctrl_t` and the probe image over the boot ROM's serial downloader (SDP),
 * jumps to it, and reads `probe_res_t` (and the edge log) back over SDP once the probe has handed
 * control back to the ROM. The Rust side mirrors this file in `src/abi.rs`; a test there checks
 * every offset against the sizes asserted here. Change both together and bump PROBE_ABI.
 */
#ifndef PROBE_ABI_H
#define PROBE_ABI_H

#include <stdint.h>
#include <stddef.h>

#define PROBE_ABI          6u
#define PROBE_FW_VERSION   0x00000308u /* 0.3.8 */

/* Where things live. The image runs from DTCM like the ToneX One probes did; the control block,
 * results and log sit in OCRAM2 above 0x2022_0000, which the boot ROM leaves alone in SDP mode. */
#define PROBE_IMAGE_ADDR   0x20000000u
#define PROBE_CTRL_ADDR    0x20230000u
#define PROBE_RES_ADDR     0x20231000u
#define PROBE_LOG_ADDR     0x20240000u
#define PROBE_LOG_MAX      32768u      /* 8-byte records: 256 KB, up to 0x2027_FFFF */

#define PROBE_CTRL_MAGIC   0x43425250u /* "PRBC" */
#define PROBE_RES_MAGIC    0x52425250u /* "PRBR", written last */

#define PROBE_MODE_LISTEN  1u
#define PROBE_MODE_FLASH   2u
#define PROBE_MODE_RAIL    3u /* opt-in contention-guarded DSE=1 rail/reset finder + all-pairs I2C */

/* probe_ctrl_t.flags bits */
#define PROBE_FLAG_PULL_SCAN    (1u << 0) /* classify pads via weak 100k PD vs 47k PU (input only) */
#define PROBE_FLAG_FLOAT_PULLUP (1u << 1) /* apply weak 47k PU to floating pads while listening (rail_mask!=0 selects subset) */
#define PROBE_FLAG_I2C_SCAN     (1u << 2) /* read-only open-drain I2C ACK scan on pulled-high LPI2C pairs */
#define PROBE_FLAG_I2C_PEEK     (1u << 3) /* read-only 16-byte raw I2C pre/post snapshots on non-EEPROM ACKs */
#define PROBE_FLAG_NET_SCAN       (1u << 4) /* input-only 22k pull-down strength + net-coupling matrix */
#define PROBE_FLAG_RAIL_NO_RESET  (1u << 5) /* MODE_RAIL: skip Phase 2 active-LOW pulls on pulled-HIGH pins */
#define PROBE_FLAG_PULL_LO_PULLUP (1u << 6) /* apply weak 47k PU to pull-down / NC-to-GND pads while listening (rail_mask!=0 selects subset) */

/* status bits */
#define PROBE_ST_BAD_CTRL     (1u << 0)
#define PROBE_ST_FLASH_INIT   (1u << 1)
#define PROBE_ST_FLASH_READ   (1u << 2)
#define PROBE_ST_NO_WATCHDOG  (1u << 3) /* the ROM left the watchdog locked: no safety net */
#define PROBE_ST_FLASH_UNSURE (1u << 4) /* no "FCFB" boot header at 0 in any read mode */

#define PROBE_PINS         128u /* GPIO1..4 x 32 bits */
#define PROBE_ADC_CH       32u  /* ADC1 ch0-15, ADC2 ch0-15 */
#define PROBE_MAX_IVT      16u
#define PROBE_I2C_BUSES     8u  /* standard RT106x LPI2C1..4 primary & alt pin pairs */
#define PROBE_I2C_MAX_PEEKS 6u  /* max non-EEPROM I2C devices snapshotted per run */
#define PROBE_I2C_PEEK_LEN  16u /* raw bytes per strictly read-only I2C snapshot */
#define PROBE_MAX_PAIRS     32u /* max input-only coupled / triggered pin pairs recorded */
#define PROBE_MAX_EXTRA_I2C 16u /* max non-standard open-drain all-pairs I2C hits */
#define PROBE_MAX_RAILS     40u /* max pull-down + pulled-high reset candidates tested in MODE_RAIL */

typedef struct {
    uint8_t scl;   /* pin index 0..127 */
    uint8_t sda;   /* pin index 0..127 */
    uint8_t addr;  /* 7-bit I2C address */
    uint8_t _pad;
} probe_extra_i2c_t;
_Static_assert(sizeof(probe_extra_i2c_t) == 4u, "probe_extra_i2c_t layout");

typedef struct {
    uint8_t  pin;          /* candidate pin index 0..127 */
    uint8_t  flags;        /* bit 0: ok, bit 1: contention (aborted 20 us), bit 2: reacted, bit 3: active_low reset pulse */
    uint8_t  adc_ch;       /* ADC channel with biggest delta (0xFF if < 200 counts) */
    uint8_t  i2c_new_bus;  /* bus index 0..7 of first newly ACKing I2C device (0xFF if none) */
    uint8_t  i2c_new_addr; /* 7-bit address of first newly ACKing I2C device */
    uint8_t  i2c_new_cnt;  /* total newly ACKing I2C addresses while held / after reset */
    uint8_t  burst_pin;    /* pin with most edges during wake/boot window (0xFF if none) */
    uint8_t  _pad;
    uint16_t adc_before;
    uint16_t adc_after;
    uint32_t burst_edges;
    uint32_t burst_min_gap;
    uint32_t rose[4];      /* OTHER watched pins that went LOW -> HIGH while candidate held */
    uint32_t fell[4];      /* OTHER watched pins that went HIGH -> LOW while candidate held */
} probe_rail_t;
_Static_assert(sizeof(probe_rail_t) == 52u, "probe_rail_t layout");

typedef struct {
    uint8_t a;     /* pin index 0..127 that received weak 22k input-only pull-up */
    uint8_t b;     /* other pin index 0..127 that reacted */
    uint8_t kind;  /* 1 = floating pads passively coupled, 2 = weak pull-down pad nudged `b` */
    uint8_t flags; /* bit 0: `b` went HIGH (else went LOW) */
} probe_pair_t;
_Static_assert(sizeof(probe_pair_t) == 4u, "probe_pair_t layout");

typedef struct {
    uint8_t bus;      /* index 0..7 in I2C_CANDIDATES */
    uint8_t addr;     /* 7-bit I2C address */
    uint8_t flags;    /* bit 0: pre_ok, bit 1: post_ok, bit 2: changed (pre != post) */
    uint8_t _pad;
    uint8_t pre[PROBE_I2C_PEEK_LEN];  /* 16 raw bytes read BEFORE the listen window (zero writes) */
    uint8_t post[PROBE_I2C_PEEK_LEN]; /* 16 raw bytes read AFTER the listen window (zero writes) */
} probe_i2c_peek_t;
_Static_assert(sizeof(probe_i2c_peek_t) == 36u, "probe_i2c_peek_t layout");

typedef struct {
    uint32_t magic;
    uint32_t abi;
    uint32_t mode;
    uint32_t window_ms;   /* listen time, clamped to 6000 */
    uint32_t watch[4];    /* GPIO1..4: pads to listen on (made GPIO inputs) */
    uint32_t adc_mask;    /* bit n < 16: ADC1 channel n; bit 16 + n: ADC2 channel n */
    uint32_t drive_hi[4]; /* reference profiles only: known rail enables driven high first */
    uint32_t seq;         /* the app's step number, echoed back */
    uint32_t flags;       /* PROBE_FLAG_* bitmask */
    uint32_t rail_mask[4];/* MODE_RAIL: candidate mask; MODE_LISTEN+FLAG_*_PULLUP: optional pull-up mask */
    uint32_t rsv[3];
} probe_ctrl_t;
_Static_assert(sizeof(probe_ctrl_t) == 88u, "probe_ctrl_t layout");

typedef struct {
    uint32_t off;       /* flash offset of the image vector table (IVT) */
    uint32_t entry;     /* IVT entry point */
    uint32_t self;      /* IVT self address (where the ROM expects it in memory) */
    uint32_t boot_data; /* IVT boot data pointer */
    uint32_t start;     /* boot data: image start address */
    uint32_t size;      /* boot data: image size */
    uint32_t csf;       /* IVT CSF pointer (signature block), 0 if unsigned */
    uint32_t dcd;       /* IVT DCD pointer, 0 if none */
} probe_ivt_t;
_Static_assert(sizeof(probe_ivt_t) == 32u, "probe_ivt_t layout");

typedef struct {
    uint32_t magic;
    uint32_t abi;
    uint32_t fw_version;
    uint32_t mode;
    uint32_t seq;
    uint32_t status;
    uint32_t cpu_hz;        /* core clock measured against the 100 kHz SysTick reference */
    uint32_t window_cycles;
    uint32_t polls;         /* pin reads during the window (sample rate = polls / window) */
    uint32_t n_log;
    uint32_t log_dropped;   /* pin changes after the log filled (still counted below) */
    uint32_t adc_rounds;
    uint32_t init[4];       /* pin levels at the start (watched bits only) */
    uint32_t fin[4];        /* and at the end */
    uint32_t edges[PROBE_PINS];
    uint32_t min_gap[PROBE_PINS];   /* shortest time between two edges, cycles (~0: fewer than 2) */
    uint32_t first_edge[PROBE_PINS];/* cycles from the start (~0: none) */
    uint16_t adc_min[PROBE_ADC_CH];
    uint16_t adc_max[PROBE_ADC_CH];
    uint32_t adc_sum[PROBE_ADC_CH];
    uint32_t adc_n[PROBE_ADC_CH];
    /* flash layout (read only; contents are treated as opaque bytes) */
    uint32_t fl_jedec;      /* mfg | type << 8 | capacity << 16 */
    uint32_t fl_sr;         /* SR1 | SR2 << 8 | SR3 << 16 */
    uint32_t fl_size;
    uint32_t fl_mode;       /* 1 = 1-bit fast read (DQS loopback), 2 = 1-bit slow (internal loopback) */
    uint32_t fl_tag0;       /* word at offset 0 ("FCFB" = 0x42464346 on a bootable RT106x flash) */
    uint32_t fl_tag400;     /* word at 0x400 (where an RT101x keeps its FCB) */
    uint32_t fl_read;       /* bytes scanned */
    uint32_t n_ivt;
    probe_ivt_t ivt[PROBE_MAX_IVT];
    uint32_t used[16];      /* bit per 64 KB block (512 blocks = 32 MB): 1 = not blank */
    /* ABI v2 extensions: pull classification, open-drain I2C scan, DCD/SDRAM summary */
    uint32_t pull_hi[4];    /* pads reading HIGH even with weak 100k internal pull-down (external pull-up) */
    uint32_t pull_lo[4];    /* pads reading LOW even with weak 47k internal pull-up (external pull-down / driven) */
    uint32_t i2c_tested;    /* bit b = candidate LPI2C bus b had both lines externally pulled HIGH and was scanned */
    uint32_t i2c_ack[PROBE_I2C_BUSES][4]; /* 128-bit ACK map per bus (7-bit addresses 0x08..0x77) */
    uint32_t fl_dcd_len;    /* length in bytes of first IVT's DCD block, 0 if none */
    uint32_t fl_sdram_br0;  /* SEMC_BR0 value written by DCD (0x402F0010), 0 if not found */
    /* ABI v3 extensions: strictly read-only 16-byte raw I2C snapshots (pre & post listen window) */
    uint32_t i2c_peek_count;
    probe_i2c_peek_t i2c_peeks[PROBE_I2C_MAX_PEEKS];
    /* ABI v4 extensions: input-only 22k pull-down strength split + passive net-coupling pairs */
    uint32_t pull_lo_22k[4]; /* pads still LOW even against 22k internal pull-up (strong PD / driven LOW) */
    uint32_t pair_count;
    probe_pair_t pairs[PROBE_MAX_PAIRS];
    /* ABI v5 extensions: opt-in MODE_RAIL contention-guarded DSE=1 sweep + all-pairs I2C hits */
    uint32_t extra_i2c_count;
    probe_extra_i2c_t extra_i2c[PROBE_MAX_EXTRA_I2C];
    uint32_t rail_count;
    probe_rail_t rails[PROBE_MAX_RAILS];
} probe_res_t;
_Static_assert(offsetof(probe_res_t, edges) == 80u, "probe_res_t.edges");
_Static_assert(offsetof(probe_res_t, adc_min) == 80u + 3u * 4u * PROBE_PINS, "probe_res_t.adc_min");
_Static_assert(offsetof(probe_res_t, fl_jedec) == 1616u + 4u * PROBE_ADC_CH * 3u, "probe_res_t.fl_jedec");
_Static_assert(offsetof(probe_res_t, pull_hi) == 2608u, "probe_res_t.pull_hi");
_Static_assert(offsetof(probe_res_t, i2c_peek_count) == 2780u, "probe_res_t.i2c_peek_count");
_Static_assert(offsetof(probe_res_t, pull_lo_22k) == 3000u, "probe_res_t.pull_lo_22k");
_Static_assert(offsetof(probe_res_t, extra_i2c_count) == 3148u, "probe_res_t.extra_i2c_count");
_Static_assert(offsetof(probe_res_t, rail_count) == 3216u, "probe_res_t.rail_count");
_Static_assert(sizeof(probe_res_t) == 5300u, "probe_res_t size");

typedef struct {
    uint32_t meta;  /* (cycles since start >> 4) << 2 | port (0..3 = GPIO1..4) */
    uint32_t value; /* that port's watched bits after the change */
} probe_rec_t;

#endif
