/* OpenRig Pedal Probe: what the app and the probe program exchange in the pedal's RAM.
 *
 * The app writes `probe_ctrl_t` and the probe image over the boot ROM's serial downloader (SDP),
 * jumps to it, and reads `probe_res_t` (and the edge log) back over SDP once the probe has handed
 * control back to the ROM. The Rust side mirrors this file in `app/src/abi.rs`; a test there
 * checks every offset against the sizes asserted here. Change both together and bump PROBE_ABI.
 */
#ifndef PROBE_ABI_H
#define PROBE_ABI_H

#include <stdint.h>
#include <stddef.h>

#define PROBE_ABI          1u
#define PROBE_FW_VERSION   0x00000100u /* 0.1.0 */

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

/* status bits */
#define PROBE_ST_BAD_CTRL     (1u << 0)
#define PROBE_ST_FLASH_INIT   (1u << 1)
#define PROBE_ST_FLASH_READ   (1u << 2)
#define PROBE_ST_NO_WATCHDOG  (1u << 3) /* the ROM left the watchdog locked: no safety net */
#define PROBE_ST_FLASH_UNSURE (1u << 4) /* no "FCFB" boot header at 0 in any read mode */

#define PROBE_PINS         128u /* GPIO1..4 x 32 bits */
#define PROBE_ADC_CH       32u  /* ADC1 ch0-15, ADC2 ch0-15 */
#define PROBE_MAX_IVT      16u

typedef struct {
    uint32_t magic;
    uint32_t abi;
    uint32_t mode;
    uint32_t window_ms;   /* listen time, clamped to 6000 */
    uint32_t watch[4];    /* GPIO1..4: pads to listen on (made GPIO inputs, pad settings kept) */
    uint32_t adc_mask;    /* bit n < 16: ADC1 channel n; bit 16 + n: ADC2 channel n */
    uint32_t drive_hi[4]; /* reference profiles only: known rail enables driven high first */
    uint32_t seq;         /* the app's step number, echoed back */
    uint32_t rsv[4];
} probe_ctrl_t;
_Static_assert(sizeof(probe_ctrl_t) == 72u, "probe_ctrl_t layout");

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
} probe_res_t;
_Static_assert(offsetof(probe_res_t, edges) == 80u, "probe_res_t.edges");
_Static_assert(offsetof(probe_res_t, adc_min) == 80u + 3u * 4u * PROBE_PINS, "probe_res_t.adc_min");
_Static_assert(offsetof(probe_res_t, fl_jedec) == 1616u + 4u * PROBE_ADC_CH * 3u, "probe_res_t.fl_jedec");
_Static_assert(sizeof(probe_res_t) == 2032u + 32u * PROBE_MAX_IVT + 64u, "probe_res_t size");

typedef struct {
    uint32_t meta;  /* (cycles since start >> 4) << 2 | port (0..3 = GPIO1..4) */
    uint32_t value; /* that port's watched bits after the change */
} probe_rec_t;

#endif
