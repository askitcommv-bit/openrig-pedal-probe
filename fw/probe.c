/* OpenRig Pedal Probe firmware: a small program the app runs from RAM on an i.MX RT1061 pedal that
 * was powered up in the boot ROM's serial downloader. It never writes flash.
 *
 *   PROBE_MODE_LISTEN: makes the chosen pads GPIO inputs (their pull / keeper settings are kept) and
 *     records every level change with its time, plus ADC levels, for a set window. Drives nothing,
 *     except `drive_hi` pads that a reference profile names (known rail enables on our own pedal).
 *   PROBE_MODE_FLASH: reads the boot flash in 1-bit SPI with no configuration commands, and keeps
 *     only layout facts: chip ID and status, where image vector tables are, which 64 KB blocks are
 *     blank. The bytes themselves are never kept or interpreted (OpenRig stays clean-room).
 *
 * Either way it ends by handing back to the boot ROM's serial downloader (ROM API runBootloader),
 * so the app can read the results over USB. A watchdog resets the chip if anything hangs.
 */
#include <stdint.h>
#include "regs.h"
#include "probe_abi.h"

#define CTRL ((volatile probe_ctrl_t *)PROBE_CTRL_ADDR)
#define RES  ((volatile probe_res_t *)PROBE_RES_ADDR)
#define LOG  ((volatile probe_rec_t *)PROBE_LOG_ADDR)

int main(void);

__attribute__((section(".text.startup"), naked, noreturn))
void _start(void) {
    __asm__ volatile(
        "cpsid i\n"
        "ldr r0, =0x2001F000\n" /* our own stack at the top of the default 128 KB DTCM */
        "mov sp, r0\n"
        "bl main\n"
        "b .\n");
}

static void zero(volatile void *p, uint32_t n) {
    volatile uint8_t *b = (volatile uint8_t *)p;
    while (n--) *b++ = 0u;
}

/* ── boot ROM API ─────────────────────────────────────────────────────────────── */

typedef struct { uint32_t option0, option1; } rom_nor_opt_t;
typedef struct { uint32_t words[128]; } rom_nor_cfg_t; /* NXP flexspi_nor_config_t, 512 bytes */
typedef struct {
    uint32_t operation, baseAddress, seqId, seqNum;
    uint8_t isParallelModeEnable, pad0[3];
    uint32_t *txBuffer;
    uint32_t txSize;
    uint32_t *rxBuffer;
    uint32_t rxSize;
} rom_xfer_t;
_Static_assert(sizeof(rom_xfer_t) == 36u, "flexspi_xfer_t is 36 bytes");
typedef struct {
    uint32_t version;
    int32_t (*init)(uint32_t, rom_nor_cfg_t *);
    int32_t (*program)(uint32_t, rom_nor_cfg_t *, uint32_t, const uint32_t *);
    int32_t (*erase_all)(uint32_t, rom_nor_cfg_t *);
    int32_t (*erase)(uint32_t, rom_nor_cfg_t *, uint32_t, uint32_t);
    int32_t (*read)(uint32_t, rom_nor_cfg_t *, uint32_t *, uint32_t, uint32_t);
    void (*clear_cache)(uint32_t);
    int32_t (*xfer)(uint32_t, rom_xfer_t *);
    int32_t (*update_lut)(uint32_t, uint32_t, const uint32_t *, uint32_t);
    int32_t (*get_config)(uint32_t, rom_nor_cfg_t *, rom_nor_opt_t *);
} rom_nor_api_t;
typedef struct {
    uint32_t version;
    const char *copyright;
    void (*runBootloader)(void *arg);
    const uint32_t *reserved0;
    const rom_nor_api_t *flexspiNorDriver;
} rom_tree_t;

static const rom_tree_t *rom_tree(void) { return *(const rom_tree_t *const *)0x0020001Cu; }

/* ── watchdog: resets the chip if a step hangs (it then boots to the ROM or IK's firmware) ───── */

static int wdog_set(uint32_t enable, uint32_t seconds) {
    WDOG3_CNT = 0xD928C520u; /* unlock */
    uint32_t t = 0u;
    while (!(WDOG3_CS & (1u << 11))) {
        if (++t > 100000u) return 0; /* locked by the ROM: no safety net, carry on */
    }
    WDOG3_TOVAL = seconds * 125u; /* 32 kHz LPO / 256 */
    WDOG3_CS = (enable ? (1u << 7) : 0u) | (1u << 5) /* UPDATE */ | (1u << 8) /* LPO */
             | (1u << 12) /* /256 */ | (1u << 13) /* 32-bit refresh */;
    t = 0u;
    while (!(WDOG3_CS & (1u << 10))) {
        if (++t > 100000u) return 0;
    }
    return 1;
}

/* Results must be in RAM, not only in the data cache, before the ROM takes over. */
static void dcache_clean(void) {
    if (!(SCB_CCR & (1u << 16))) return;
    SCB_CSSELR = 0u;
    __asm__ volatile("dsb" ::: "memory");
    uint32_t ccsidr = SCB_CCSIDR;
    uint32_t sets = (ccsidr >> 13) & 0x7FFFu;
    do {
        uint32_t ways = (ccsidr >> 3) & 0x3FFu;
        do {
            SCB_DCCSW = (sets << 5) | (ways << 30);
        } while (ways--);
    } while (sets--);
    __asm__ volatile("dsb" ::: "memory");
    __asm__ volatile("isb" ::: "memory");
}

static void delay_cycles(uint32_t cyc) {
    uint32_t t0 = DWT_CYCCNT;
    while ((uint32_t)(DWT_CYCCNT - t0) < cyc) {}
}

static void back_to_rom(uint32_t cpu_hz) {
    /* Guard fast (< 1 s) runs (such as single-pin MODE_RAIL) against re-entering the boot ROM
     * before the host closes its prior SDP HID handle (~80 ms after JUMP_ADDRESS), then cleanly
     * detach USB1 D+ for 150 ms so Windows/macOS/Linux/Android always re-enumerates fresh. */
    uint32_t ms = cpu_hz / 1000u;
    if (ms > 0u) {
        delay_cycles(ms * 150u);
        if (CCM_CCGR6 & 3u) {
            USB1_USBCMD &= ~USB_USBCMD_RS;
        }
        delay_cycles(ms * 150u);
    }
    SYST_CSR = 0u;
    dcache_clean();
    (void)wdog_set(0u, 1u);
    __asm__ volatile("dsb\nisb" ::: "memory");
    const rom_tree_t *tree = rom_tree();
    static uint32_t arg;
    arg = 0xEB110000u; /* tag 0xEB, serial downloader, USB */
    tree->runBootloader(&arg);
    for (;;) {}
}

/* ── core clock, measured against the 100 kHz SysTick reference ─────────────────────────── */

static uint32_t measure_cpu_hz(void) {
    SYST_CSR = 0u;
    SYST_RVR = 0x00FFFFFFu;
    SYST_CVR = 0u;
    SYST_CSR = 1u; /* enabled, external reference */
    uint32_t s0 = SYST_CVR;
    while (((s0 - SYST_CVR) & 0x00FFFFFFu) == 0u) {}
    s0 = SYST_CVR;
    uint32_t c0 = DWT_CYCCNT;
    while (((s0 - SYST_CVR) & 0x00FFFFFFu) < 1000u) {} /* 10 ms */
    uint32_t c1 = DWT_CYCCNT;
    SYST_CSR = 0u;
    return (c1 - c0) * 100u;
}

/* ── pads ───────────────────────────────────────────────────────────────────────── */

/* Mux register of GPIO<port+1> bit `bit`, or 0 where no pad exists. */
static uint32_t pad_mux(uint32_t port, uint32_t bit) {
    switch (port) {
    case 0: return bit < 16u ? MUX_AD_B0(bit) : MUX_AD_B1(bit - 16u);
    case 1: return bit < 16u ? MUX_B0(bit) : MUX_B1(bit - 16u);
    case 2:
        if (bit < 12u) return MUX_SD_B1(bit);
        if (bit < 18u) return MUX_SD_B0(bit - 12u);
        if (bit < 28u) return MUX_EMC(bit + 14u); /* EMC_32..41 */
        return 0u;
    case 3: return MUX_EMC(bit);
    default: return 0u;
    }
}

/* The boot flash (FlexSPI A: SD_B1_06..11) is never touched while listening. */
static uint32_t safe_mask(uint32_t port, uint32_t mask) {
    if (port == 2u) mask &= ~(0x3Fu << 6) & 0x0FFFFFFFu;
    return mask;
}

static void pads_to_inputs(const uint32_t watch[4], const uint32_t drive_hi[4]) {
    CCM_CCGR0 |= 3u << 30; /* gpio2 */
    CCM_CCGR1 |= 3u << 26; /* gpio1 */
    CCM_CCGR2 |= 3u << 26; /* gpio3 */
    CCM_CCGR3 |= 3u << 12; /* gpio4 */
    volatile uint32_t *gpr[4] = { &GPR26, &GPR27, &GPR28, &GPR29 };
    for (uint32_t p = 0; p < 4u; p++) {
        uint32_t all = watch[p] | drive_hi[p];
        FGPIO_GDIR(p) &= ~watch[p];
        *gpr[p] |= all;
        for (uint32_t b = 0; b < 32u; b++) {
            if (!(all & (1u << b))) continue;
            uint32_t mux = pad_mux(p, b);
            if (mux) REG32(mux) = MUX_ALT5_GPIO;
        }
        if (drive_hi[p]) {
            FGPIO_DR(p) |= drive_hi[p];
            FGPIO_GDIR(p) |= drive_hi[p];
        }
    }
}

/* ── ADC ────────────────────────────────────────────────────────────────────────── */

static void adc_init(uint32_t base) {
    ADC_CFG(base) = (2u << 2) | (3u << 0) | (1u << 4) | (3u << 8) | (2u << 14); /* 12-bit, async clk, long sample, avg 16 */
    ADC_GC(base) = (1u << 0) | (1u << 5);
    ADC_GC(base) |= 1u << 7; /* calibrate */
    for (uint32_t t = 0; t < 200000u && (ADC_GC(base) & (1u << 7)); t++) {}
}

/* Pad settings for strictly input-mode pull classification and open-drain I2C:
 *   bit 16: HYS (hysteresis), bits 15:14: PUS (0=100k PD, 1=47k PU, 2=100k PU, 3=22k PU),
 *   bit 13: PUE (1=pull), bit 12: PKE (1=enable), bit 11: ODE (open-drain), bits 5:3: DSE. */
#define PAD_PD_100K  ((1u << 16) | (0u << 14) | (1u << 13) | (1u << 12))
#define PAD_PU_47K   ((1u << 16) | (1u << 14) | (1u << 13) | (1u << 12))
#define PAD_PU_22K   ((1u << 16) | (3u << 14) | (1u << 13) | (1u << 12))
#define PAD_WEAK_OUT ((1u << 16) | (1u << 3)) /* DSE=1 (R0 ~150-260 Ohm, weakest output), HYS=1, PKE=0 */
#define PAD_I2C_OD   ((1u << 16) | (2u << 14) | (1u << 13) | (1u << 12) | (1u << 11) | (6u << 3))
#define MUX_GPIO_SION (MUX_ALT5_GPIO | 0x10u)

/* GPIO1 bits wired to ADC1/ADC2 inputs on RT106x: AD_B0_12..15 (bits 12..15) and AD_B1_00..15 (bits 16..31).
 * Never leave an internal pull-up active on these during analog pot steps. */
#define GPIO1_ADC_MASK 0xFFFFF000u

/* Classify every watched pad in pure input mode using weak 100k pull-down vs 47k pull-up,
 * restoring original SW_PAD_CTL immediately. Optionally leaves 47k PU on floating pads
 * (`PROBE_FLAG_FLOAT_PULLUP`, for active-LOW buttons without external pull-ups) and/or on
 * external pull-down pads (`PROBE_FLAG_PULL_LO_PULLUP`, for normally-closed-to-GND buttons
 * that open to floating when pressed, e.g. TONEX Plug). When `float_mask` is non-NULL and
 * non-zero, only matching candidate pads receive 47k PU (including GPIO1 ADC pads when
 * explicitly requested on knobless devices); otherwise all non-ADC candidates receive 47k PU. */
static void scan_pad_pulls(const uint32_t m[4], uint32_t cpu_hz, uint32_t pull_hi[4],
                           uint32_t pull_lo[4], uint32_t pu_flags, const uint32_t *float_mask,
                           uint32_t adc_mask, uint32_t out_saved[4][32],
                           uint32_t out_pu_mask[4]) {
    uint32_t saved_pad[4][32];
    uint32_t pre_lvl[4];
    uint32_t pu_sel[4];
    uint32_t settle = cpu_hz / 2000u; /* 0.5 ms */
    int has_float_mask = float_mask &&
                         ((float_mask[0] | float_mask[1] | float_mask[2] | float_mask[3]) != 0u);

    /* Snapshot every port's resting level before mutating any SW_PAD_CTL so cross-port
     * passively coupled traces cannot contaminate higher ports' pre_lvl readings. */
    for (uint32_t p = 0; p < 4u; p++) {
        pre_lvl[p] = FGPIO_PSR(p) & m[p];
        pull_hi[p] = 0u;
        pull_lo[p] = 0u;
        pu_sel[p] = 0u;
        if (out_pu_mask) out_pu_mask[p] = 0u;
    }

    for (uint32_t p = 0; p < 4u; p++) {
        for (uint32_t b = 0; b < 32u; b++) {
            if (!(m[p] & (1u << b))) continue;
            uint32_t mux = pad_mux(p, b);
            if (!mux) continue;
            uint32_t v = REG32(PAD_OF(mux));
            saved_pad[p][b] = v;
            if (out_saved) out_saved[p][b] = v;
            REG32(PAD_OF(mux)) = PAD_PU_47K;
        }
    }
    delay_cycles(settle);
    for (uint32_t p = 0; p < 4u; p++) {
        pull_lo[p] = (~FGPIO_PSR(p)) & m[p];
    }

    /* Run 100k pull-down SECOND (1.5 ms) so every floating pad discharges back to 0 V before
     * restoring i.MX RT106x's default 0x10B0 bus keeper (otherwise the keeper latches floating
     * pads permanently HIGH at 3.3 V, tripping battery-powered shutdown lines on TONEX Plug). */
    for (uint32_t p = 0; p < 4u; p++) {
        for (uint32_t b = 0; b < 32u; b++) {
            if (!(m[p] & (1u << b))) continue;
            uint32_t mux = pad_mux(p, b);
            if (!mux) continue;
            REG32(PAD_OF(mux)) = PAD_PD_100K;
        }
    }
    delay_cycles(settle * 3u);
    for (uint32_t p = 0; p < 4u; p++) {
        pull_hi[p] = FGPIO_PSR(p) & m[p];
    }

    for (uint32_t p = 0; p < 4u; p++) {
        uint32_t floating = m[p] & ~pull_hi[p] & ~pull_lo[p];
        uint32_t sel = 0u;
        if (pu_flags & PROBE_FLAG_FLOAT_PULLUP) {
            uint32_t fl_sel = has_float_mask ? (floating & float_mask[p]) : floating;
            if (!has_float_mask && p == 0u && adc_mask) fl_sel &= ~GPIO1_ADC_MASK;
            sel |= fl_sel;
        }
        if (pu_flags & PROBE_FLAG_PULL_LO_PULLUP) {
            /* When both FLOAT_PULLUP and PULL_LO_PULLUP are set, float_mask restricts only
             * floating pads so safe-floating profiles keep 47k PU on every NC pull-down pad. */
            uint32_t lo_sel = (has_float_mask && !(pu_flags & PROBE_FLAG_FLOAT_PULLUP))
                                  ? (pull_lo[p] & float_mask[p])
                                  : pull_lo[p];
            if (p == 0u && adc_mask) lo_sel &= ~GPIO1_ADC_MASK;
            sel |= lo_sel;
        }
        pu_sel[p] = sel;
        if (out_pu_mask) out_pu_mask[p] = sel;
    }

    /* Recharge only floating pads that are NOT receiving 47k PU and rested HIGH before the scan
     * so bus keepers restore each untouched floating pad's exact pre-scan state. */
    int any_hi = 0;
    for (uint32_t p = 0; p < 4u; p++) {
        uint32_t floating = m[p] & ~pull_hi[p] & ~pull_lo[p];
        uint32_t restore_hi = (floating & ~pu_sel[p]) & pre_lvl[p];
        if (p == 0u && adc_mask) restore_hi &= ~GPIO1_ADC_MASK;
        for (uint32_t b = 0; b < 32u; b++) {
            if (!(restore_hi & (1u << b))) continue;
            uint32_t mux = pad_mux(p, b);
            if (!mux) continue;
            REG32(PAD_OF(mux)) = PAD_PU_47K;
            any_hi = 1;
        }
    }
    if (any_hi) delay_cycles(settle);

    for (uint32_t p = 0; p < 4u; p++) {
        for (uint32_t b = 0; b < 32u; b++) {
            if (!(m[p] & (1u << b))) continue;
            uint32_t mux = pad_mux(p, b);
            if (!mux) continue;
            if (pu_sel[p] & (1u << b)) {
                REG32(PAD_OF(mux)) = PAD_PU_47K;
            } else {
                REG32(PAD_OF(mux)) = saved_pad[p][b];
            }
        }
    }
    delay_cycles(settle);
}

/* Input-only (GDIR=0, max ~150 uA) 22k pull-down strength split and passive net-coupling scan:
 *  1) Measures which `pull_lo` pads stay LOW even against 22k internal PU (`pull_lo_22k`),
 *     separating driven-LOW / <=10k straps from weak 22k-68k pull-down resistors (EN/RESET inputs).
 *  2) Tests floating pads one-by-one with 22k PU against 100k PD on all other floating pads to find
 *     passively coupled trace/resistor pin pairs (e.g. MCLK/BCLK/WCLK bridges) without driving outputs.
 *  3) Nudges each weak-pull-down pad one-by-one with 22k PU (still input-only) for 2 ms and records
 *     if any other watched pad reacts (e.g. a companion chip enable/reset waking up a status line). */
static void scan_net_coupling(const uint32_t m[4], const uint32_t pull_hi[4],
                              const uint32_t pull_lo[4], uint32_t cpu_hz, volatile probe_res_t *r) {
    uint32_t saved_pad[4][32];
    uint32_t settle = cpu_hz / 2000u;     /* 0.5 ms */
    uint32_t pair_wait = cpu_hz / 12500u; /* 80 us */
    uint32_t trig_wait = cpu_hz / 500u;   /* 2 ms */

    for (uint32_t p = 0; p < 4u; p++) {
        r->pull_lo_22k[p] = 0u;
        for (uint32_t b = 0; b < 32u; b++) {
            if (!(m[p] & (1u << b))) continue;
            uint32_t mux = pad_mux(p, b);
            if (mux) saved_pad[p][b] = REG32(PAD_OF(mux));
        }
    }

    /* 1) Strong vs weak pull-downs: apply 22k PU to every `pull_lo` pad in input mode. */
    for (uint32_t p = 0; p < 4u; p++) {
        for (uint32_t b = 0; b < 32u; b++) {
            if (!(pull_lo[p] & (1u << b))) continue;
            uint32_t mux = pad_mux(p, b);
            if (mux) REG32(PAD_OF(mux)) = PAD_PU_22K;
        }
    }
    delay_cycles(settle);
    uint32_t lo22[4];
    for (uint32_t p = 0; p < 4u; p++) {
        lo22[p] = (~FGPIO_PSR(p)) & pull_lo[p];
        r->pull_lo_22k[p] = lo22[p];
    }
    for (uint32_t p = 0; p < 4u; p++) {
        for (uint32_t b = 0; b < 32u; b++) {
            if (!(pull_lo[p] & (1u << b))) continue;
            uint32_t mux = pad_mux(p, b);
            if (mux) REG32(PAD_OF(mux)) = saved_pad[p][b];
        }
    }
    delay_cycles(settle);

    /* 2) Floating-pad passive coupling matrix (all floating pads start at 100k PD). */
    uint32_t fl[4];
    for (uint32_t p = 0; p < 4u; p++) {
        fl[p] = m[p] & ~pull_hi[p] & ~pull_lo[p];
        for (uint32_t b = 0; b < 32u; b++) {
            if (!(fl[p] & (1u << b))) continue;
            uint32_t mux = pad_mux(p, b);
            if (mux) REG32(PAD_OF(mux)) = PAD_PD_100K;
        }
    }
    delay_cycles(settle);
    uint32_t base_fl[4];
    for (uint32_t p = 0; p < 4u; p++) base_fl[p] = FGPIO_PSR(p) & fl[p];

    uint32_t n_pairs = 0u;
    for (uint32_t p = 0; p < 4u; p++) {
        for (uint32_t b = 0; b < 32u; b++) {
            if (!(fl[p] & (1u << b))) continue;
            uint32_t mux = pad_mux(p, b);
            if (!mux) continue;
            uint32_t idx_a = p * 32u + b;
            REG32(PAD_OF(mux)) = PAD_PU_22K;
            delay_cycles(pair_wait);
            for (uint32_t q = p; q < 4u; q++) {
                uint32_t rose = (FGPIO_PSR(q) & fl[q]) & ~base_fl[q];
                if (q == p) rose &= (b == 31u) ? 0u : ~((1u << (b + 1u)) - 1u); /* only j > i */
                while (rose && n_pairs < PROBE_MAX_PAIRS) {
                    uint32_t jb = (uint32_t)__builtin_ctz(rose);
                    rose &= rose - 1u;
                    volatile probe_pair_t *pr = &r->pairs[n_pairs++];
                    pr->a = (uint8_t)idx_a;
                    pr->b = (uint8_t)(q * 32u + jb);
                    pr->kind = 1u;
                    pr->flags = 1u;
                }
            }
            REG32(PAD_OF(mux)) = PAD_PD_100K;
            delay_cycles(pair_wait);
        }
    }

    /* Ensure the last floating pad tested fully discharges under 100k PD before restoring
     * saved SW_PAD_CTL (0x10B0 bus keeper). */
    delay_cycles(settle * 3u);

    /* Restore all pads before checking weak-pull-down trigger reactions. */
    for (uint32_t p = 0; p < 4u; p++) {
        for (uint32_t b = 0; b < 32u; b++) {
            if (!(m[p] & (1u << b))) continue;
            uint32_t mux = pad_mux(p, b);
            if (mux) REG32(PAD_OF(mux)) = saved_pad[p][b];
        }
    }
    delay_cycles(cpu_hz / 500u); /* 2 ms */

    /* 3) Weak pull-down trigger scan: nudge each pad in (pull_lo & ~lo22) with 22k PU (input-only). */
    uint32_t base_all[4];
    for (uint32_t p = 0; p < 4u; p++) base_all[p] = FGPIO_PSR(p) & m[p];
    for (uint32_t p = 0; p < 4u; p++) {
        uint32_t weak = pull_lo[p] & ~lo22[p];
        for (uint32_t b = 0; b < 32u; b++) {
            if (!(weak & (1u << b))) continue;
            uint32_t mux = pad_mux(p, b);
            if (!mux) continue;
            uint32_t idx_a = p * 32u + b;
            REG32(PAD_OF(mux)) = PAD_PU_22K;
            delay_cycles(trig_wait);
            for (uint32_t q = 0; q < 4u; q++) {
                uint32_t now_q = FGPIO_PSR(q) & m[q];
                uint32_t diff = now_q ^ base_all[q];
                if (q == p) diff &= ~(1u << b);
                while (diff && n_pairs < PROBE_MAX_PAIRS) {
                    uint32_t jb = (uint32_t)__builtin_ctz(diff);
                    diff &= diff - 1u;
                    volatile probe_pair_t *pr = &r->pairs[n_pairs++];
                    pr->a = (uint8_t)idx_a;
                    pr->b = (uint8_t)(q * 32u + jb);
                    pr->kind = 2u;
                    pr->flags = (now_q & (1u << jb)) ? 1u : 0u;
                }
            }
            REG32(PAD_OF(mux)) = saved_pad[p][b];
            delay_cycles(settle);
        }
    }
    r->pair_count = n_pairs;
    delay_cycles(cpu_hz / 500u); /* 2 ms settle before listen */
}

/* Strictly read-only, open-drain I2C ACK scan on standard RT106x LPI2C1..4 pin pairs.
 * Only scans a pair when BOTH SCL and SDA stay HIGH even against a weak 100k pull-down
 * (proving external pull-up resistors are fitted), and sends ONLY 7-bit read pings (zero writes). */
typedef struct {
    uint8_t scl_port, scl_bit;
    uint8_t sda_port, sda_bit;
} i2c_pair_t;

static const i2c_pair_t I2C_CANDIDATES[PROBE_I2C_BUSES] = {
    { 0u, 16u, 0u, 17u }, /* 0: LPI2C1     AD_B1_00 (SCL) / AD_B1_01 (SDA) */
    { 1u,  4u, 1u,  5u }, /* 1: LPI2C2     B0_04    (SCL) / B0_05    (SDA)  (TONEX Pedal) */
    { 2u, 11u, 2u, 10u }, /* 2: LPI2C2_ALT SD_B1_11 (SCL) / SD_B1_10 (SDA)  (ToneX One) */
    { 0u, 23u, 0u, 22u }, /* 3: LPI2C3     AD_B1_07 (SCL) / AD_B1_06 (SDA) */
    { 3u, 22u, 3u, 21u }, /* 4: LPI2C3_ALT EMC_22   (SCL) / EMC_21   (SDA) */
    { 0u, 12u, 0u, 13u }, /* 5: LPI2C4     AD_B0_12 (SCL) / AD_B0_13 (SDA) */
    { 3u, 12u, 3u, 11u }, /* 6: LPI2C4_ALT EMC_12   (SCL) / EMC_11   (SDA) */
    { 2u,  4u, 2u,  5u }, /* 7: LPI2C1_ALT SD_B1_04 (SCL) / SD_B1_05 (SDA) */
};

static inline void od_hi(uint8_t p, uint8_t b) { FGPIO_GDIR(p) &= ~(1u << b); }
static inline void od_lo(uint8_t p, uint8_t b) { FGPIO_DR(p) &= ~(1u << b); FGPIO_GDIR(p) |= (1u << b); }
static inline int  od_rd(uint8_t p, uint8_t b) { return (FGPIO_PSR(p) & (1u << b)) ? 1 : 0; }

/* Release SCL high and allow bounded clock stretching (~200 us) for MCU slaves (e.g. RT1011). */
static inline void od_scl_hi_wait(const i2c_pair_t *bus, uint32_t half_bit) {
    od_hi(bus->scl_port, bus->scl_bit);
    for (uint32_t t = 0; t < 20u && !od_rd(bus->scl_port, bus->scl_bit); t++) {
        delay_cycles(half_bit);
    }
    delay_cycles(half_bit);
}

/* Strictly read-only raw I2C read: START -> (addr7<<1 | 1) -> read `len` bytes -> NACK -> STOP.
 * Sends ZERO write bytes so it cannot modify registers on digipots, codecs, or GPIO expanders. */
static int i2c_read_raw(const i2c_pair_t *bus, uint8_t addr7, uint32_t half_bit,
                        volatile uint8_t *out, uint32_t len) {
    od_hi(bus->sda_port, bus->sda_bit);
    od_hi(bus->scl_port, bus->scl_bit);
    delay_cycles(half_bit);
    if (!od_rd(bus->scl_port, bus->scl_bit) || !od_rd(bus->sda_port, bus->sda_bit)) return 0;

    /* START */
    od_lo(bus->sda_port, bus->sda_bit);
    delay_cycles(half_bit);
    od_lo(bus->scl_port, bus->scl_bit);
    delay_cycles(half_bit);

    uint8_t addr_r = (uint8_t)((addr7 << 1) | 1u);
    for (int i = 7; i >= 0; i--) {
        if (addr_r & (1u << i)) od_hi(bus->sda_port, bus->sda_bit);
        else                    od_lo(bus->sda_port, bus->sda_bit);
        delay_cycles(half_bit);
        od_scl_hi_wait(bus, half_bit);
        od_lo(bus->scl_port, bus->scl_bit);
        delay_cycles(half_bit);
    }

    /* Slave ACK */
    od_hi(bus->sda_port, bus->sda_bit);
    delay_cycles(half_bit);
    od_scl_hi_wait(bus, half_bit);
    int ack = !od_rd(bus->sda_port, bus->sda_bit);
    od_lo(bus->scl_port, bus->scl_bit);
    delay_cycles(half_bit);

    if (ack) {
        for (uint32_t k = 0; k < len; k++) {
            uint8_t v = 0u;
            od_hi(bus->sda_port, bus->sda_bit);
            for (int bit = 7; bit >= 0; bit--) {
                delay_cycles(half_bit);
                od_scl_hi_wait(bus, half_bit);
                if (od_rd(bus->sda_port, bus->sda_bit)) v |= (uint8_t)(1u << bit);
                od_lo(bus->scl_port, bus->scl_bit);
            }
            if (out) out[k] = v;
            /* Master ACK for all bytes except the final byte (Master NACK releases SDA cleanly). */
            if (k + 1u < len) od_lo(bus->sda_port, bus->sda_bit);
            else              od_hi(bus->sda_port, bus->sda_bit);
            delay_cycles(half_bit);
            od_scl_hi_wait(bus, half_bit);
            od_lo(bus->scl_port, bus->scl_bit);
            delay_cycles(half_bit);
        }
    }

    /* STOP */
    od_lo(bus->sda_port, bus->sda_bit);
    delay_cycles(half_bit);
    od_scl_hi_wait(bus, half_bit);
    od_hi(bus->sda_port, bus->sda_bit);
    delay_cycles(half_bit);
    return ack;
}

static int i2c_ping_read(const i2c_pair_t *bus, uint8_t addr7, uint32_t half_bit) {
    uint8_t dummy = 0u;
    return i2c_read_raw(bus, addr7, half_bit, &dummy, 1u);
}

static void scan_i2c_buses(uint32_t cpu_hz, volatile probe_res_t *r, int do_peek_pre) {
    CCM_CCGR0 |= 3u << 30;
    CCM_CCGR1 |= 3u << 26;
    CCM_CCGR2 |= 3u << 26;
    CCM_CCGR3 |= 3u << 12;
    volatile uint32_t *gpr[4] = { &GPR26, &GPR27, &GPR28, &GPR29 };
    uint32_t half_bit = cpu_hz / 100000u; /* ~10 us half-bit -> ~50 kHz I2C */
    uint32_t settle = cpu_hz / 2000u;

    for (uint32_t i = 0; i < PROBE_I2C_BUSES; i++) {
        const i2c_pair_t *bus = &I2C_CANDIDATES[i];
        uint32_t scl_mux = pad_mux(bus->scl_port, bus->scl_bit);
        uint32_t sda_mux = pad_mux(bus->sda_port, bus->sda_bit);
        if (!scl_mux || !sda_mux) continue;

        uint32_t saved_scl_mux = REG32(scl_mux);
        uint32_t saved_sda_mux = REG32(sda_mux);
        uint32_t saved_scl_pad = REG32(PAD_OF(scl_mux));
        uint32_t saved_sda_pad = REG32(PAD_OF(sda_mux));
        uint32_t saved_scl_gpr = *gpr[bus->scl_port];
        uint32_t saved_sda_gpr = *gpr[bus->sda_port];

        FGPIO_GDIR(bus->scl_port) &= ~(1u << bus->scl_bit);
        FGPIO_GDIR(bus->sda_port) &= ~(1u << bus->sda_bit);
        *gpr[bus->scl_port] |= (1u << bus->scl_bit);
        *gpr[bus->sda_port] |= (1u << bus->sda_bit);
        REG32(scl_mux) = MUX_GPIO_SION;
        REG32(sda_mux) = MUX_GPIO_SION;

        /* Confirm BOTH lines stay HIGH against 100k internal pull-down (real external pull-ups). */
        REG32(PAD_OF(scl_mux)) = PAD_PD_100K;
        REG32(PAD_OF(sda_mux)) = PAD_PD_100K;
        delay_cycles(settle);
        int both_pu = od_rd(bus->scl_port, bus->scl_bit) && od_rd(bus->sda_port, bus->sda_bit);

        if (both_pu) {
            REG32(PAD_OF(scl_mux)) = PAD_I2C_OD;
            REG32(PAD_OF(sda_mux)) = PAD_I2C_OD;
            delay_cycles(settle);
            r->i2c_tested |= (1u << i);
            for (uint8_t addr = 0x08u; addr <= 0x77u; addr++) {
                if (i2c_ping_read(bus, addr, half_bit)) {
                    r->i2c_ack[i][addr >> 5] |= (1u << (addr & 31u));
                    /* Snapshot non-EEPROM devices (skip 0x50..0x57 EEPROMs). */
                    if (do_peek_pre && (addr < 0x50u || addr > 0x57u) &&
                        r->i2c_peek_count < PROBE_I2C_MAX_PEEKS) {
                        volatile probe_i2c_peek_t *pk = &r->i2c_peeks[r->i2c_peek_count++];
                        pk->bus = (uint8_t)i;
                        pk->addr = addr;
                        pk->flags = 0u;
                        pk->_pad = 0u;
                        if (i2c_read_raw(bus, addr, half_bit, pk->pre, PROBE_I2C_PEEK_LEN)) {
                            pk->flags |= 1u;
                        }
                    }
                }
            }
        }

        /* Restore pads identically to how we found them */
        FGPIO_GDIR(bus->scl_port) &= ~(1u << bus->scl_bit);
        FGPIO_GDIR(bus->sda_port) &= ~(1u << bus->sda_bit);
        REG32(PAD_OF(scl_mux)) = saved_scl_pad;
        REG32(PAD_OF(sda_mux)) = saved_sda_pad;
        REG32(scl_mux) = saved_scl_mux;
        REG32(sda_mux) = saved_sda_mux;
        *gpr[bus->scl_port] = saved_scl_gpr;
        *gpr[bus->sda_port] = saved_sda_gpr;
    }
}

/* Re-reads every device recorded in `r->i2c_peeks` AFTER the listen window and flags any change. */
static void peek_i2c_post(uint32_t cpu_hz, volatile probe_res_t *r) {
    uint32_t count = r->i2c_peek_count;
    if (count == 0u || count > PROBE_I2C_MAX_PEEKS) return;
    volatile uint32_t *gpr[4] = { &GPR26, &GPR27, &GPR28, &GPR29 };
    uint32_t half_bit = cpu_hz / 100000u;
    uint32_t settle = cpu_hz / 2000u;

    for (uint32_t idx = 0; idx < count; idx++) {
        volatile probe_i2c_peek_t *pk = &r->i2c_peeks[idx];
        if (pk->bus >= PROBE_I2C_BUSES) continue;
        const i2c_pair_t *bus = &I2C_CANDIDATES[pk->bus];
        uint32_t scl_mux = pad_mux(bus->scl_port, bus->scl_bit);
        uint32_t sda_mux = pad_mux(bus->sda_port, bus->sda_bit);
        if (!scl_mux || !sda_mux) continue;

        uint32_t saved_scl_mux = REG32(scl_mux);
        uint32_t saved_sda_mux = REG32(sda_mux);
        uint32_t saved_scl_pad = REG32(PAD_OF(scl_mux));
        uint32_t saved_sda_pad = REG32(PAD_OF(sda_mux));
        uint32_t saved_scl_gpr = *gpr[bus->scl_port];
        uint32_t saved_sda_gpr = *gpr[bus->sda_port];

        FGPIO_GDIR(bus->scl_port) &= ~(1u << bus->scl_bit);
        FGPIO_GDIR(bus->sda_port) &= ~(1u << bus->sda_bit);
        *gpr[bus->scl_port] |= (1u << bus->scl_bit);
        *gpr[bus->sda_port] |= (1u << bus->sda_bit);
        REG32(scl_mux) = MUX_GPIO_SION;
        REG32(sda_mux) = MUX_GPIO_SION;
        REG32(PAD_OF(scl_mux)) = PAD_I2C_OD;
        REG32(PAD_OF(sda_mux)) = PAD_I2C_OD;
        delay_cycles(settle);

        if (i2c_read_raw(bus, pk->addr, half_bit, pk->post, PROBE_I2C_PEEK_LEN)) {
            pk->flags |= 2u;
            if (pk->flags & 1u) {
                for (uint32_t k = 0; k < PROBE_I2C_PEEK_LEN; k++) {
                    if (pk->pre[k] != pk->post[k]) {
                        pk->flags |= 4u;
                        break;
                    }
                }
            }
        }

        FGPIO_GDIR(bus->scl_port) &= ~(1u << bus->scl_bit);
        FGPIO_GDIR(bus->sda_port) &= ~(1u << bus->sda_bit);
        REG32(PAD_OF(scl_mux)) = saved_scl_pad;
        REG32(PAD_OF(sda_mux)) = saved_sda_pad;
        REG32(scl_mux) = saved_scl_mux;
        REG32(sda_mux) = saved_sda_mux;
        *gpr[bus->scl_port] = saved_scl_gpr;
        *gpr[bus->sda_port] = saved_sda_gpr;
    }
}

/* ── listen ─────────────────────────────────────────────────────────────────────── */

static uint32_t g_last[PROBE_PINS];

static inline uint32_t read_snvs_bits(uint32_t snvs_mask) {
    if (!snvs_mask) return 0u;
    uint32_t g5 = GPIO5_PSR & 7u;         /* bits 0..2: WAKEUP, PMIC_ON_REQ, PMIC_STBY_REQ */
    uint32_t btn = (SNVS_HPSR >> 6) & 1u; /* bit 6: ONOFF button */
    return ((g5 << 28) | (btn << 31)) & snvs_mask;
}

static void listen(uint32_t window_ms, const uint32_t watch[4], uint32_t adc_mask,
                   const uint32_t drive_hi[4], const uint32_t float_mask[4], uint32_t flags) {
    volatile probe_res_t *r = RES;
    uint32_t m[4], d[4];
    for (uint32_t p = 0; p < 4u; p++) {
        d[p] = safe_mask(p, drive_hi[p]); /* a driven pad is never also listened to */
        m[p] = safe_mask(p, watch[p]) & ~d[p];
    }
    uint32_t snvs_mask = watch[2] & 0xF0000000u;
    if (snvs_mask) {
        CCM_CCGR1 |= (3u << 30);              /* CG15: gpio5_clk_enable (read-only PSR) */
        CCM_CCGR5 |= (3u << 28) | (3u << 30); /* CG14/CG15: snvs_hp / snvs_lp clk enable */
    }
    pads_to_inputs(m, d);

    /* Let a driven rail settle (80 ms when a verified rail is enabled, 20 ms otherwise) before
     * I2C scan, pull classification, and net-coupling scan. */
    uint32_t driven = d[0] | d[1] | d[2] | d[3];
    delay_cycles(driven ? (r->cpu_hz / 1000u) * 80u : (r->cpu_hz / 50u));

    /* Run open-drain I2C scan BEFORE pull/net scans so floating codec PDN pins (e.g. AK4619VN
     * GPIO_B1_04) are not transiently pulled low before the I2C ACK check. */
    if (flags & (PROBE_FLAG_I2C_SCAN | PROBE_FLAG_I2C_PEEK)) {
        scan_i2c_buses(r->cpu_hz, r, (flags & PROBE_FLAG_I2C_PEEK) != 0u);
    }

    uint32_t float_saved[4][32];
    uint32_t float_pu_mask[4] = { 0u, 0u, 0u, 0u };
    int float_pu_applied = 0;
    if (flags & (PROBE_FLAG_PULL_SCAN | PROBE_FLAG_FLOAT_PULLUP | PROBE_FLAG_PULL_LO_PULLUP)) {
        uint32_t phi[4], plo[4];
        uint32_t pu_flags = flags & (PROBE_FLAG_FLOAT_PULLUP | PROBE_FLAG_PULL_LO_PULLUP);
        scan_pad_pulls(m, r->cpu_hz, phi, plo, pu_flags, pu_flags ? float_mask : 0, adc_mask,
                       pu_flags ? float_saved : 0, pu_flags ? float_pu_mask : 0);
        float_pu_applied = (pu_flags != 0u);
        for (uint32_t p = 0; p < 4u; p++) {
            r->pull_hi[p] = phi[p];
            r->pull_lo[p] = plo[p];
        }
        if (flags & PROBE_FLAG_NET_SCAN) {
            scan_net_coupling(m, phi, plo, r->cpu_hz, r);
        }
    }

    if (adc_mask) {
        CCM_CCGR1 |= (3u << 16) | (3u << 8); /* adc1, adc2 */
        if (adc_mask & 0xFFFFu) adc_init(ADC1_BASE);
        if (adc_mask >> 16) adc_init(ADC2_BASE);
    }
    for (uint32_t i = 0; i < PROBE_PINS; i++) {
        r->min_gap[i] = 0xFFFFFFFFu;
        r->first_edge[i] = 0xFFFFFFFFu;
    }
    for (uint32_t c = 0; c < PROBE_ADC_CH; c++) r->adc_min[c] = 0xFFFFu;

    /* Let floating / pulled-up pads settle before sampling init[]. Capacitive companion-chip
     * pull-downs (e.g. CYBT-343026 / analog bias caps on TONEX Plug) can take ~105 ms to charge
     * through the 47k internal pull-up, so wait 180 ms when pull-ups are active. */
    if (flags & (PROBE_FLAG_FLOAT_PULLUP | PROBE_FLAG_PULL_LO_PULLUP)) {
        delay_cycles((r->cpu_hz / 1000u) * 180u); /* 180 ms */
    } else if (flags & (PROBE_FLAG_I2C_SCAN | PROBE_FLAG_I2C_PEEK | PROBE_FLAG_PULL_SCAN |
                        PROBE_FLAG_NET_SCAN)) {
        delay_cycles(r->cpu_hz / 333u); /* 3 ms */
    }

    if (window_ms > 6000u) window_ms = 6000u;
    uint32_t win = (r->cpu_hz / 1000u) * window_ms; /* < 2^32 up to 700 MHz x 6 s */
    r->window_cycles = win;

    uint32_t snvs_cur = read_snvs_bits(snvs_mask);
    uint32_t prev[4];
    for (uint32_t p = 0; p < 4u; p++) {
        prev[p] = FGPIO_PSR(p) & m[p];
    }
    prev[2] |= snvs_cur;
    for (uint32_t p = 0; p < 4u; p++) {
        r->init[p] = prev[p];
    }
    uint32_t n_log = 0u, dropped = 0u, polls = 0u, adc_rounds = 0u;
    uint32_t adc_ch = 0u, adc_busy = 0u;
    uint32_t adc_gap = r->cpu_hz / 20000u; /* one ADC step every 50 us */
    uint32_t start = DWT_CYCCNT;
    uint32_t next_adc = start;
    for (uint32_t i = 0; i < PROBE_PINS; i++) g_last[i] = start;

    for (;;) {
        if (snvs_mask && (polls & 255u) == 0u) {
            snvs_cur = read_snvs_bits(snvs_mask);
        }
        uint32_t v[4];
        v[0] = FGPIO_PSR(0) & m[0];
        v[1] = FGPIO_PSR(1) & m[1];
        v[2] = (FGPIO_PSR(2) & m[2]) | snvs_cur;
        v[3] = FGPIO_PSR(3) & m[3];
        uint32_t now = DWT_CYCCNT;
        polls++;
        uint32_t el = now - start;
        if ((v[0] ^ prev[0]) | (v[1] ^ prev[1]) | (v[2] ^ prev[2]) | (v[3] ^ prev[3])) {
            for (uint32_t p = 0; p < 4u; p++) {
                uint32_t ch = v[p] ^ prev[p];
                if (!ch) continue;
                if (n_log < PROBE_LOG_MAX) {
                    LOG[n_log].meta = ((el >> 4) << 2) | p;
                    LOG[n_log].value = v[p];
                    n_log++;
                } else {
                    dropped++;
                }
                while (ch) {
                    uint32_t b = (uint32_t)__builtin_ctz(ch);
                    ch &= ch - 1u;
                    uint32_t i = p * 32u + b;
                    r->edges[i]++;
                    if (r->first_edge[i] == 0xFFFFFFFFu) {
                        r->first_edge[i] = el;
                    } else {
                        uint32_t gap = now - g_last[i];
                        if (gap < r->min_gap[i]) r->min_gap[i] = gap;
                    }
                    g_last[i] = now;
                }
                prev[p] = v[p];
            }
        }
        if (el >= win) break;
        if (adc_mask && (int32_t)(now - next_adc) >= 0) {
            next_adc = now + adc_gap;
            uint32_t base = adc_ch < 16u ? ADC1_BASE : ADC2_BASE;
            if (adc_busy) {
                if (ADC_HS(base) & 1u) {
                    uint16_t val = (uint16_t)(ADC_R0(base) & 0xFFFu);
                    if (val < r->adc_min[adc_ch]) r->adc_min[adc_ch] = val;
                    if (val > r->adc_max[adc_ch]) r->adc_max[adc_ch] = val;
                    r->adc_sum[adc_ch] += val;
                    r->adc_n[adc_ch]++;
                    adc_busy = 0u;
                    do {
                        adc_ch = (adc_ch + 1u) & 31u;
                        if (adc_ch == 0u) adc_rounds++;
                    } while (!(adc_mask & (1u << adc_ch)));
                }
            } else {
                ADC_HC0(base) = adc_ch & 15u;
                adc_busy = 1u;
            }
        }
    }
    for (uint32_t p = 0; p < 4u; p++) r->fin[p] = prev[p];
    r->n_log = n_log;
    r->log_dropped = dropped;
    r->polls = polls;
    r->adc_rounds = adc_rounds;
    if (float_pu_applied &&
        ((float_pu_mask[0] | float_pu_mask[1] | float_pu_mask[2] | float_pu_mask[3]) != 0u)) {
        /* Discharge pulled-up floating pads to 0 V before restoring SW_PAD_CTL so bus keepers
         * never latch floating pads HIGH across ROM handoff. */
        for (uint32_t p = 0; p < 4u; p++) {
            for (uint32_t b = 0; b < 32u; b++) {
                if (!(float_pu_mask[p] & (1u << b))) continue;
                uint32_t mux = pad_mux(p, b);
                if (mux) REG32(PAD_OF(mux)) = PAD_PD_100K;
            }
        }
        delay_cycles((r->cpu_hz / 2000u) * 3u); /* 1.5 ms */
        for (uint32_t p = 0; p < 4u; p++) {
            for (uint32_t b = 0; b < 32u; b++) {
                if (!(float_pu_mask[p] & (1u << b))) continue;
                uint32_t mux = pad_mux(p, b);
                if (mux) REG32(PAD_OF(mux)) = float_saved[p][b];
            }
        }
        delay_cycles(r->cpu_hz / 2000u); /* 0.5 ms */
    }
    if (flags & PROBE_FLAG_I2C_PEEK) {
        peek_i2c_post(r->cpu_hz, r);
    }
}

/* --- rail_find (opt-in contention-guarded DSE=1 sweep + all-pairs I2C) --- */

static uint16_t adc_sample_avg(uint32_t ch) {
    uint32_t base = ch < 16u ? ADC1_BASE : ADC2_BASE;
    uint32_t sum = 0u;
    for (uint32_t k = 0; k < 4u; k++) {
        ADC_HC0(base) = ch & 15u;
        for (uint32_t t = 0; t < 50000u && !(ADC_HS(base) & 1u); t++) {}
        sum += (uint32_t)(ADC_R0(base) & 0xFFFu);
    }
    return (uint16_t)(sum >> 2);
}

static int is_std_i2c_pin(uint8_t port, uint8_t bit) {
    for (uint32_t i = 0; i < PROBE_I2C_BUSES; i++) {
        if ((I2C_CANDIDATES[i].scl_port == port && I2C_CANDIDATES[i].scl_bit == bit) ||
            (I2C_CANDIDATES[i].sda_port == port && I2C_CANDIDATES[i].sda_bit == bit)) {
            return 1;
        }
    }
    return 0;
}

/* Open-drain all-pairs I2C scan on externally pulled-HIGH pins NOT already in I2C_CANDIDATES. */
static void scan_extra_i2c_pairs(const uint32_t phi[4], uint32_t cpu_hz, volatile probe_res_t *r) {
    uint8_t pins[12];
    uint32_t n = 0u;
    for (uint32_t p = 0; p < 4u && n < 12u; p++) {
        for (uint32_t b = 0; b < 32u && n < 12u; b++) {
            if (!(phi[p] & (1u << b))) continue;
            if (is_std_i2c_pin((uint8_t)p, (uint8_t)b)) continue;
            if (!pad_mux(p, b)) continue;
            pins[n++] = (uint8_t)(p * 32u + b);
        }
    }
    if (n < 2u) return;

    volatile uint32_t *gpr[4] = { &GPR26, &GPR27, &GPR28, &GPR29 };
    uint32_t half_bit = cpu_hz / 160000u; /* ~6.25 us -> ~80 kHz open-drain I2C */
    uint32_t settle = cpu_hz / 5000u;     /* 0.2 ms */

    for (uint32_t i = 0; i < n && r->extra_i2c_count < PROBE_MAX_EXTRA_I2C; i++) {
        uint8_t sp = pins[i] >> 5, sb = pins[i] & 31u;
        uint32_t smux = pad_mux(sp, sb);
        uint32_t saved_smux = REG32(smux), saved_spad = REG32(PAD_OF(smux)), saved_sgpr = *gpr[sp];
        FGPIO_GDIR(sp) &= ~(1u << sb);
        *gpr[sp] |= (1u << sb);
        REG32(smux) = MUX_GPIO_SION;
        REG32(PAD_OF(smux)) = PAD_I2C_OD;

        for (uint32_t j = 0; j < n && r->extra_i2c_count < PROBE_MAX_EXTRA_I2C; j++) {
            if (i == j) continue;
            uint8_t dp = pins[j] >> 5, db = pins[j] & 31u;
            uint32_t dmux = pad_mux(dp, db);
            uint32_t saved_dmux = REG32(dmux), saved_dpad = REG32(PAD_OF(dmux)), saved_dgpr = *gpr[dp];
            FGPIO_GDIR(dp) &= ~(1u << db);
            *gpr[dp] |= (1u << db);
            REG32(dmux) = MUX_GPIO_SION;
            REG32(PAD_OF(dmux)) = PAD_I2C_OD;
            delay_cycles(settle);

            /* Skip shorted pairs where pulling SCL low also pulls SDA low. */
            od_lo(sp, sb);
            delay_cycles(half_bit);
            int shorted = !od_rd(dp, db);
            od_hi(sp, sb);
            delay_cycles(half_bit);

            if (!shorted && od_rd(sp, sb) && od_rd(dp, db)) {
                i2c_pair_t bus = { sp, sb, dp, db };
                for (uint8_t addr = 0x08u; addr <= 0x77u; addr++) {
                    if (i2c_ping_read(&bus, addr, half_bit)) {
                        if (r->extra_i2c_count < PROBE_MAX_EXTRA_I2C) {
                            volatile probe_extra_i2c_t *h = &r->extra_i2c[r->extra_i2c_count++];
                            h->scl = pins[i];
                            h->sda = pins[j];
                            h->addr = addr;
                            h->_pad = 0u;
                        }
                    }
                }
            }

            FGPIO_GDIR(dp) &= ~(1u << db);
            REG32(PAD_OF(dmux)) = saved_dpad;
            REG32(dmux) = saved_dmux;
            *gpr[dp] = saved_dgpr;
        }

        FGPIO_GDIR(sp) &= ~(1u << sb);
        REG32(PAD_OF(smux)) = saved_spad;
        REG32(smux) = saved_smux;
        *gpr[sp] = saved_sgpr;
    }
}

/* Quick open-drain check on standard I2C_CANDIDATES for any address not in `base_ack`.
 * Skips any bus that includes `skip_pin` so a candidate pin never false-triggers its own LPI2C bus. */
static void scan_i2c_new_acks(uint32_t cpu_hz, const uint32_t base_ack[PROBE_I2C_BUSES][4],
                              uint8_t skip_pin, uint8_t *out_bus, uint8_t *out_addr, uint8_t *out_cnt) {
    *out_bus = 0xFFu;
    *out_addr = 0u;
    *out_cnt = 0u;
    volatile uint32_t *gpr[4] = { &GPR26, &GPR27, &GPR28, &GPR29 };
    uint32_t half_bit = cpu_hz / 100000u;
    uint32_t settle = cpu_hz / 4000u;

    for (uint32_t i = 0; i < PROBE_I2C_BUSES; i++) {
        const i2c_pair_t *bus = &I2C_CANDIDATES[i];
        uint8_t scl_idx = (uint8_t)(bus->scl_port * 32u + bus->scl_bit);
        uint8_t sda_idx = (uint8_t)(bus->sda_port * 32u + bus->sda_bit);
        if (scl_idx == skip_pin || sda_idx == skip_pin) continue;
        uint32_t scl_mux = pad_mux(bus->scl_port, bus->scl_bit);
        uint32_t sda_mux = pad_mux(bus->sda_port, bus->sda_bit);
        if (!scl_mux || !sda_mux) continue;
        uint32_t saved_smux = REG32(scl_mux), saved_dmux = REG32(sda_mux);
        uint32_t saved_spad = REG32(PAD_OF(scl_mux)), saved_dpad = REG32(PAD_OF(sda_mux));
        uint32_t saved_sgpr = *gpr[bus->scl_port], saved_dgpr = *gpr[bus->sda_port];

        FGPIO_GDIR(bus->scl_port) &= ~(1u << bus->scl_bit);
        FGPIO_GDIR(bus->sda_port) &= ~(1u << bus->sda_bit);
        *gpr[bus->scl_port] |= (1u << bus->scl_bit);
        *gpr[bus->sda_port] |= (1u << bus->sda_bit);
        REG32(scl_mux) = MUX_GPIO_SION;
        REG32(sda_mux) = MUX_GPIO_SION;
        REG32(PAD_OF(scl_mux)) = PAD_PD_100K;
        REG32(PAD_OF(sda_mux)) = PAD_PD_100K;
        delay_cycles(settle);
        int both_pu = od_rd(bus->scl_port, bus->scl_bit) && od_rd(bus->sda_port, bus->sda_bit);

        if (both_pu) {
            REG32(PAD_OF(scl_mux)) = PAD_I2C_OD;
            REG32(PAD_OF(sda_mux)) = PAD_I2C_OD;
            delay_cycles(settle);
            for (uint8_t addr = 0x08u; addr <= 0x77u; addr++) {
                if (base_ack[i][addr >> 5] & (1u << (addr & 31u))) continue;
                if (i2c_ping_read(bus, addr, half_bit)) {
                    if (*out_bus == 0xFFu) {
                        *out_bus = (uint8_t)i;
                        *out_addr = addr;
                    }
                    if (*out_cnt < 255u) (*out_cnt)++;
                }
            }
        }

        FGPIO_GDIR(bus->scl_port) &= ~(1u << bus->scl_bit);
        FGPIO_GDIR(bus->sda_port) &= ~(1u << bus->sda_bit);
        REG32(PAD_OF(scl_mux)) = saved_spad;
        REG32(PAD_OF(sda_mux)) = saved_dpad;
        REG32(scl_mux) = saved_smux;
        REG32(sda_mux) = saved_dmux;
        *gpr[bus->scl_port] = saved_sgpr;
        *gpr[bus->sda_port] = saved_dgpr;
    }
}

static uint32_t g_rail_edges[PROBE_PINS];
static uint32_t g_rail_mgap[PROBE_PINS];

static void rail_find(const uint32_t watch[4], uint32_t adc_mask,
                      const uint32_t drive_hi[4], const uint32_t rail_mask[4],
                      uint32_t flags) {
    volatile probe_res_t *r = RES;
    uint32_t m[4], d[4], allow[4];
    for (uint32_t p = 0; p < 4u; p++) {
        d[p] = safe_mask(p, drive_hi[p]);
        m[p] = safe_mask(p, watch[p]) & ~d[p];
        allow[p] = safe_mask(p, rail_mask[p]) & m[p];
    }
    pads_to_inputs(m, d);

    uint32_t driven = d[0] | d[1] | d[2] | d[3];
    delay_cycles(driven ? (r->cpu_hz / 1000u) * 80u : (r->cpu_hz / 50u));

    /* Baseline I2C scan before pull tests (matches listen() setup order). */
    scan_i2c_buses(r->cpu_hz, r, 0);
    uint32_t base_i2c[PROBE_I2C_BUSES][4];
    for (uint32_t i = 0; i < PROBE_I2C_BUSES; i++) {
        for (uint32_t w = 0; w < 4u; w++) base_i2c[i][w] = r->i2c_ack[i][w];
    }

    /* Baseline pull classification. */
    uint32_t phi[4], plo[4];
    scan_pad_pulls(m, r->cpu_hz, phi, plo, 0u, 0, adc_mask, 0, 0);
    for (uint32_t p = 0; p < 4u; p++) {
        r->pull_hi[p] = phi[p];
        r->pull_lo[p] = plo[p];
    }

    /* Open-drain all-pairs I2C scan on non-standard pulled-HIGH pins.
     * Skipped when PROBE_FLAG_RAIL_NO_RESET is set (pulls pins LOW at DSE=6, which shuts off
     * battery-powered devices with pulled-HIGH power-hold lines) and masked by `allow`. */
    if (!(flags & PROBE_FLAG_RAIL_NO_RESET)) {
        uint32_t phi_allow[4];
        for (uint32_t p = 0; p < 4u; p++) phi_allow[p] = phi[p] & allow[p];
        scan_extra_i2c_pairs(phi_allow, r->cpu_hz, r);
    }

    /* Initialize ADCs after I2C/pull scans (same proven order as listen()). */
    if (adc_mask) {
        CCM_CCGR1 |= (3u << 16) | (3u << 8);
        if (adc_mask & 0xFFFFu) adc_init(ADC1_BASE);
        if (adc_mask >> 16) adc_init(ADC2_BASE);
    }

    /* Baseline ADCs (after 3 ms settle). */
    delay_cycles(r->cpu_hz / 333u);
    uint16_t base_adc[PROBE_ADC_CH];
    for (uint32_t c = 0; c < PROBE_ADC_CH; c++) {
        base_adc[c] = (adc_mask & (1u << c)) ? adc_sample_avg(c) : 0u;
    }

    uint32_t hold_hi_cycles = (r->cpu_hz / 1000u) * 250u;   /* 250 ms rail-enable wake window */
    uint32_t reset_lo_cycles = (r->cpu_hz / 1000u) * 20u;   /* 20 ms active-LOW reset pulse */
    uint32_t boot_listen_cycles = (r->cpu_hz / 1000u) * 500u; /* 500 ms post-reset boot monitor */
    uint32_t n_rails = 0u;
    uint32_t n_log = 0u;
    int captured_burst_log = 0;

    /* Phase 1: Pull-down candidates driven HIGH at DSE=1 (20 us contention check -> 250 ms wake window). */
    for (uint32_t p = 0; p < 4u && n_rails < PROBE_MAX_RAILS; p++) {
        uint32_t cand = plo[p] & allow[p];
        for (uint32_t b = 0; b < 32u && n_rails < PROBE_MAX_RAILS; b++) {
            if (!(cand & (1u << b))) continue;
            uint32_t mux = pad_mux(p, b);
            if (!mux) continue;
            uint32_t bit = 1u << b;
            uint32_t idx = p * 32u + b;
            uint32_t saved_mux = REG32(mux);
            uint32_t saved_pad = REG32(PAD_OF(mux));

            /* Refresh pre-candidate pin levels so floating I2C pads discharged earlier never false-trigger FELL. */
            uint32_t pre_psr[4];
            for (uint32_t q = 0; q < 4u; q++) pre_psr[q] = FGPIO_PSR(q) & m[q];

            volatile probe_rail_t *pr = &r->rails[n_rails++];
            pr->pin = (uint8_t)idx;
            pr->flags = 0u;
            pr->adc_ch = 0xFFu;
            pr->i2c_new_bus = 0xFFu;
            pr->i2c_new_addr = 0u;
            pr->i2c_new_cnt = 0u;
            pr->burst_pin = 0xFFu;
            pr->_pad = 0u;
            pr->adc_before = 0u;
            pr->adc_after = 0u;
            pr->burst_edges = 0u;
            pr->burst_min_gap = 0xFFFFFFFFu;
            for (uint32_t q = 0; q < 4u; q++) { pr->rose[q] = 0u; pr->fell[q] = 0u; }

            /* 1) Contention check at minimum drive strength (DSE=1, ~150-260 Ohm) for 20 us. */
            REG32(mux) = MUX_GPIO_SION;
            REG32(PAD_OF(mux)) = PAD_WEAK_OUT;
            FGPIO_DR(p) |= bit;
            FGPIO_GDIR(p) |= bit;
            delay_cycles(r->cpu_hz / 50000u); /* 20 us */
            int ok = (FGPIO_PSR(p) & bit) != 0u;

            if (!ok) {
                /* Contention / hard-LOW: abort immediately at 20 us! */
                FGPIO_GDIR(p) &= ~bit;
                REG32(PAD_OF(mux)) = saved_pad;
                REG32(mux) = saved_mux;
                pr->flags = 2u;
                delay_cycles(r->cpu_hz / 200u); /* 5 ms */
                continue;
            }

            /* 2) Clean HIGH achieved: hold at DSE=1 for 250 ms and monitor every other pin. */
            pr->flags = 1u;
            uint32_t om[4];
            for (uint32_t q = 0; q < 4u; q++) om[q] = m[q];
            om[p] &= ~bit;
            for (uint32_t i = 0; i < PROBE_PINS; i++) {
                g_rail_edges[i] = 0u;
                g_rail_mgap[i] = 0xFFFFFFFFu;
            }
            uint32_t prev[4];
            for (uint32_t q = 0; q < 4u; q++) prev[q] = FGPIO_PSR(q) & om[q];
            uint32_t t0 = DWT_CYCCNT;
            for (uint32_t i = 0; i < PROBE_PINS; i++) g_last[i] = t0;
            while ((uint32_t)(DWT_CYCCNT - t0) < hold_hi_cycles) {
                uint32_t v[4];
                v[0] = FGPIO_PSR(0) & om[0];
                v[1] = FGPIO_PSR(1) & om[1];
                v[2] = FGPIO_PSR(2) & om[2];
                v[3] = FGPIO_PSR(3) & om[3];
                if ((v[0] ^ prev[0]) | (v[1] ^ prev[1]) | (v[2] ^ prev[2]) | (v[3] ^ prev[3])) {
                    uint32_t now = DWT_CYCCNT;
                    for (uint32_t q = 0; q < 4u; q++) {
                        uint32_t ch = v[q] ^ prev[q];
                        if (!ch) continue;
                        while (ch) {
                            uint32_t qb = (uint32_t)__builtin_ctz(ch);
                            ch &= ch - 1u;
                            uint32_t qi = q * 32u + qb;
                            if (g_rail_edges[qi] > 0u) {
                                uint32_t gap = now - g_last[qi];
                                if (gap < g_rail_mgap[qi]) g_rail_mgap[qi] = gap;
                            }
                            g_rail_edges[qi]++;
                            g_last[qi] = now;
                        }
                        prev[q] = v[q];
                    }
                }
            }

            /* 3) Record steady pin changes vs fresh pre_psr, biggest burst, biggest ADC jump, and new I2C ACKs. */
            int reacted = 0;
            for (uint32_t q = 0; q < 4u; q++) {
                uint32_t now_q = FGPIO_PSR(q) & om[q];
                uint32_t rose = now_q & ~pre_psr[q];
                uint32_t fell = (~now_q) & pre_psr[q];
                pr->rose[q] = rose;
                pr->fell[q] = fell;
                if (rose | fell) reacted = 1;
            }
            uint32_t best_e = 0u;
            for (uint32_t i = 0; i < PROBE_PINS; i++) {
                if (g_rail_edges[i] > best_e) {
                    best_e = g_rail_edges[i];
                    pr->burst_pin = (uint8_t)i;
                    pr->burst_edges = best_e;
                    pr->burst_min_gap = g_rail_mgap[i];
                }
            }
            if (best_e >= 2u) reacted = 1;

            if (adc_mask) {
                uint32_t best_d = 199u; /* require >= 200 counts */
                for (uint32_t c = 0; c < PROBE_ADC_CH; c++) {
                    if (!(adc_mask & (1u << c))) continue;
                    uint16_t a = adc_sample_avg(c);
                    uint32_t diff = a > base_adc[c] ? (uint32_t)(a - base_adc[c]) : (uint32_t)(base_adc[c] - a);
                    if (diff > best_d) {
                        best_d = diff;
                        pr->adc_ch = (uint8_t)c;
                        pr->adc_before = base_adc[c];
                        pr->adc_after = a;
                    }
                }
                if (pr->adc_ch != 0xFFu) reacted = 1;
            }

            uint8_t nb, na, nc;
            scan_i2c_new_acks(r->cpu_hz, base_i2c, (uint8_t)idx, &nb, &na, &nc);
            pr->i2c_new_bus = nb;
            pr->i2c_new_addr = na;
            pr->i2c_new_cnt = nc;
            if (nc > 0u) reacted = 1;

            if (reacted) pr->flags |= 4u;

            /* 4) Release candidate pin back to input and let caps discharge. */
            FGPIO_GDIR(p) &= ~bit;
            REG32(PAD_OF(mux)) = saved_pad;
            REG32(mux) = saved_mux;
            delay_cycles((r->cpu_hz / 1000u) * 40u); /* 40 ms */
        }
    }

    /* Phase 2: Active-LOW Reset Finder on externally pulled-HIGH non-I2C pins.
     * Skipped when PROBE_FLAG_RAIL_NO_RESET is set (e.g. battery-powered devices where
     * pulling a power-hold pin LOW shuts the unit off). */
    for (uint32_t p = 0; p < 4u && n_rails < PROBE_MAX_RAILS && !(flags & PROBE_FLAG_RAIL_NO_RESET); p++) {
        uint32_t cand = phi[p] & allow[p];
        for (uint32_t b = 0; b < 32u && n_rails < PROBE_MAX_RAILS; b++) {
            if (!(cand & (1u << b))) continue;
            if (is_std_i2c_pin((uint8_t)p, (uint8_t)b)) continue; /* never jam LPI2C1..4 */
            uint32_t mux = pad_mux(p, b);
            if (!mux) continue;
            uint32_t bit = 1u << b;
            uint32_t idx = p * 32u + b;
            uint32_t saved_mux = REG32(mux);
            uint32_t saved_pad = REG32(PAD_OF(mux));

            uint32_t pre_psr[4];
            for (uint32_t q = 0; q < 4u; q++) pre_psr[q] = FGPIO_PSR(q) & m[q];

            volatile probe_rail_t *pr = &r->rails[n_rails++];
            pr->pin = (uint8_t)idx;
            pr->flags = 8u; /* bit 3: active-LOW reset test */
            pr->adc_ch = 0xFFu;
            pr->i2c_new_bus = 0xFFu;
            pr->i2c_new_addr = 0u;
            pr->i2c_new_cnt = 0u;
            pr->burst_pin = 0xFFu;
            pr->_pad = 0u;
            pr->adc_before = 0u;
            pr->adc_after = 0u;
            pr->burst_edges = 0u;
            pr->burst_min_gap = 0xFFFFFFFFu;
            for (uint32_t q = 0; q < 4u; q++) { pr->rose[q] = 0u; pr->fell[q] = 0u; }

            /* 1) Contention check pulling LOW at DSE=1 for 20 us. */
            REG32(mux) = MUX_GPIO_SION;
            REG32(PAD_OF(mux)) = PAD_WEAK_OUT;
            FGPIO_DR(p) &= ~bit;
            FGPIO_GDIR(p) |= bit;
            delay_cycles(r->cpu_hz / 50000u); /* 20 us */
            int ok = (FGPIO_PSR(p) & bit) == 0u;

            if (!ok) {
                /* Actively driven HIGH (e.g. companion MCU output): abort immediately at 20 us! */
                FGPIO_GDIR(p) &= ~bit;
                REG32(PAD_OF(mux)) = saved_pad;
                REG32(mux) = saved_mux;
                pr->flags = 8u | 2u;
                delay_cycles(r->cpu_hz / 200u); /* 5 ms */
                continue;
            }

            /* 2) Clean LOW achieved: hold LOW for 20 ms (hardware reset pulse) and check which
             *    OTHER pins flip/tri-state while the companion MCU is held in reset. */
            pr->flags = 8u | 1u;
            delay_cycles(reset_lo_cycles);
            uint32_t om[4];
            for (uint32_t q = 0; q < 4u; q++) om[q] = m[q];
            om[p] &= ~bit;
            int reacted = 0;
            for (uint32_t q = 0; q < 4u; q++) {
                uint32_t held_q = FGPIO_PSR(q) & om[q];
                uint32_t rose = held_q & ~pre_psr[q];
                uint32_t fell = (~held_q) & pre_psr[q];
                pr->rose[q] = rose;
                pr->fell[q] = fell;
                if (rose | fell) reacted = 1;
            }

            /* 3) Release back to input (rising edge exits reset) and monitor 500 ms for boot packets! */
            FGPIO_GDIR(p) &= ~bit;
            REG32(PAD_OF(mux)) = saved_pad;
            REG32(mux) = saved_mux;
            delay_cycles(r->cpu_hz / 2000u); /* 0.5 ms rise settle */

            for (uint32_t i = 0; i < PROBE_PINS; i++) {
                g_rail_edges[i] = 0u;
                g_rail_mgap[i] = 0xFFFFFFFFu;
            }
            uint32_t prev[4];
            for (uint32_t q = 0; q < 4u; q++) prev[q] = FGPIO_PSR(q) & om[q];
            uint32_t log_start = n_log;
            uint32_t init_snap[4];
            for (uint32_t q = 0; q < 4u; q++) init_snap[q] = prev[q];
            uint32_t t0 = DWT_CYCCNT;
            for (uint32_t i = 0; i < PROBE_PINS; i++) g_last[i] = t0;
            while ((uint32_t)(DWT_CYCCNT - t0) < boot_listen_cycles) {
                uint32_t v[4];
                v[0] = FGPIO_PSR(0) & om[0];
                v[1] = FGPIO_PSR(1) & om[1];
                v[2] = FGPIO_PSR(2) & om[2];
                v[3] = FGPIO_PSR(3) & om[3];
                if ((v[0] ^ prev[0]) | (v[1] ^ prev[1]) | (v[2] ^ prev[2]) | (v[3] ^ prev[3])) {
                    uint32_t now = DWT_CYCCNT;
                    uint32_t el = now - t0;
                    for (uint32_t q = 0; q < 4u; q++) {
                        uint32_t ch = v[q] ^ prev[q];
                        if (!ch) continue;
                        if (!captured_burst_log && n_log < PROBE_LOG_MAX) {
                            LOG[n_log].meta = ((el >> 4) << 2) | q;
                            LOG[n_log].value = v[q];
                            n_log++;
                        }
                        while (ch) {
                            uint32_t qb = (uint32_t)__builtin_ctz(ch);
                            ch &= ch - 1u;
                            uint32_t qi = q * 32u + qb;
                            if (g_rail_edges[qi] > 0u) {
                                uint32_t gap = now - g_last[qi];
                                if (gap < g_rail_mgap[qi]) g_rail_mgap[qi] = gap;
                            }
                            g_rail_edges[qi]++;
                            g_last[qi] = now;
                        }
                        prev[q] = v[q];
                    }
                }
            }

            uint32_t best_e = 0u;
            for (uint32_t i = 0; i < PROBE_PINS; i++) {
                if (g_rail_edges[i] > best_e) {
                    best_e = g_rail_edges[i];
                    pr->burst_pin = (uint8_t)i;
                    pr->burst_edges = best_e;
                    pr->burst_min_gap = g_rail_mgap[i];
                }
            }
            if (best_e >= 2u) {
                reacted = 1;
                if (!captured_burst_log && best_e >= 6u) {
                    captured_burst_log = 1;
                    for (uint32_t q = 0; q < 4u; q++) r->init[q] = init_snap[q];
                    r->n_log = n_log;
                }
            }
            if (!captured_burst_log) n_log = log_start; /* reclaim log if no UART burst */

            /* Also note any persistent post-reset state changes or newly ACKing I2C devices. */
            uint8_t nb, na, nc;
            scan_i2c_new_acks(r->cpu_hz, base_i2c, (uint8_t)idx, &nb, &na, &nc);
            pr->i2c_new_bus = nb;
            pr->i2c_new_addr = na;
            pr->i2c_new_cnt = nc;
            if (nc > 0u) reacted = 1;

            if (reacted) pr->flags |= 4u;
            delay_cycles((r->cpu_hz / 1000u) * 40u); /* 40 ms */
        }
    }
    r->rail_count = n_rails;
}

/* ── flash layout ───────────────────────────────────────────────────────────────── */

#define LUT_CMD_SDR   0x01u
#define LUT_RADDR_SDR 0x02u
#define LUT_READ_SDR  0x09u
#define LUT_DUMMY_SDR 0x0Cu
#define LUT_STOP      0x00u
#define LUT_OP(i, pad, op)        (((uint32_t)(i) << 10) | ((uint32_t)(pad) << 8) | (uint32_t)(op))
#define LUT_PAIR(a, b, c, d, e, f) (LUT_OP(a, b, c) | (LUT_OP(d, e, f) << 16))
#define FCFB 0x42464346u

static rom_nor_cfg_t g_cfg;
static uint32_t g_chunk[32];

/* One-pad command that reads 4 bytes back (JEDEC ID, a status register). */
static uint32_t rom_cmd_read4(const rom_nor_api_t *api, uint8_t cmd) {
    uint32_t lut[4] = { LUT_PAIR(LUT_CMD_SDR, 0u, cmd, LUT_READ_SDR, 0u, 4u), 0u, 0u, 0u };
    uint32_t rx = 0xFFFFFFFFu;
    rom_xfer_t xf;
    zero(&xf, sizeof(xf));
    xf.operation = 3u; /* read */
    xf.seqId = 14u;
    xf.seqNum = 1u;
    xf.rxBuffer = &rx;
    xf.rxSize = 4u;
    if (api->update_lut(0u, 14u, lut, 1u) != 0) return 0xFFFFFFFFu;
    if (api->xfer(0u, &xf) != 0) return 0xFFFFFFFFu;
    return rx;
}

/* Strictly read-only 1-pad SPI configuration: no device-mode or config commands at init. */
static int flash_setup(const rom_nor_api_t *api, uint32_t mode) {
    static const uint32_t OPTS[2] = { 0xC0000001u, 0xC0000000u };
    uint32_t saved = CCM_CSCMR1 & 0x7Fu;
    for (uint32_t i = 0; i < 2u; i++) {
        zero(&g_cfg, sizeof(g_cfg));
        rom_nor_opt_t opt = { OPTS[i], 0u };
        if (api->get_config(0u, &g_cfg, &opt) != 0) continue;
        uint8_t *f = (uint8_t *)&g_cfg;
        uint32_t size = g_cfg.words[20];
        uint32_t abits = size > 16u * 1024u * 1024u ? 32u : 24u;
        f[0x0C] = mode == 1u ? 1u : 0u; /* sample clock: DQS loopback / internal */
        f[0x0D] = 3u;
        f[0x0E] = 3u;
        f[0x10] = 0u; /* deviceModeCfgEnable off: nothing is written to the flash */
        f[0x1C] = 0u; /* configCmdEnable off */
        f[0x45] = 1u; /* one data pad */
        f[0x46] = 1u; /* 30 MHz */
        if (mode == 1u) {
            g_cfg.words[32] = LUT_PAIR(LUT_CMD_SDR, 0u, abits == 32u ? 0x0Cu : 0x0Bu, LUT_RADDR_SDR, 0u, abits);
            g_cfg.words[33] = LUT_PAIR(LUT_DUMMY_SDR, 0u, 8u, LUT_READ_SDR, 0u, 4u);
            g_cfg.words[34] = 0u;
        } else {
            g_cfg.words[32] = LUT_PAIR(LUT_CMD_SDR, 0u, abits == 32u ? 0x13u : 0x03u, LUT_RADDR_SDR, 0u, abits);
            g_cfg.words[33] = LUT_PAIR(LUT_READ_SDR, 0u, 4u, LUT_STOP, 0u, 0u);
            g_cfg.words[34] = 0u;
        }
        g_cfg.words[35] = 0u;
        int32_t rc = api->init(0u, &g_cfg);
        CCM_CSCMR1 = (CCM_CSCMR1 & ~0x7Fu) | saved;
        if (rc == 0) {
            if (api->clear_cache) api->clear_cache(0u);
            /* /WP and /HOLD (SD_B1_10/11) pulled up, not driven: 1-pad reads need them high. */
            const uint32_t pu = (1u << 16) | (3u << 14) | (1u << 13) | (1u << 12) | (6u << 3);
            REG32(PAD_OF(MUX_SD_B1(10))) = pu;
            REG32(MUX_SD_B1(10)) = MUX_ALT5_GPIO;
            REG32(PAD_OF(MUX_SD_B1(11))) = pu;
            REG32(MUX_SD_B1(11)) = MUX_ALT5_GPIO;
            return 1;
        }
    }
    return 0;
}

static int flash_read(const rom_nor_api_t *api, uint32_t off, uint32_t len) {
    return api->read(0u, &g_cfg, g_chunk, off, len) == 0;
}

static void flash_layout(void) {
    volatile probe_res_t *r = RES;
    const rom_tree_t *tree = rom_tree();
    const rom_nor_api_t *api = tree ? tree->flexspiNorDriver : 0;
    if (!api) {
        r->status |= PROBE_ST_FLASH_INIT;
        return;
    }
    uint32_t mode = 0u;
    for (uint32_t m = 1u; m <= 2u && !mode; m++) {
        if (!flash_setup(api, m)) continue;
        if (flash_read(api, 0u, 4u) && g_chunk[0] == FCFB) mode = m;
    }
    if (!mode) {
        /* No boot header in either mode: report what the slow mode reads, marked unsure. */
        if (!flash_setup(api, 2u)) {
            r->status |= PROBE_ST_FLASH_INIT;
            return;
        }
        mode = 2u;
        r->status |= PROBE_ST_FLASH_UNSURE;
    }
    r->fl_mode = mode;
    uint32_t jedec = rom_cmd_read4(api, 0x9Fu) & 0x00FFFFFFu;
    r->fl_jedec = jedec;
    r->fl_sr = (rom_cmd_read4(api, 0x05u) & 0xFFu) | ((rom_cmd_read4(api, 0x35u) & 0xFFu) << 8)
             | ((rom_cmd_read4(api, 0x15u) & 0xFFu) << 16);

    uint32_t size = g_cfg.words[20];
    uint32_t cap = (jedec >> 16) & 0xFFu;
    if ((size == 0u || size > 64u * 1024u * 1024u) && cap >= 0x13u && cap <= 0x19u) size = 1u << cap;
    if (size > 32u * 1024u * 1024u) size = 32u * 1024u * 1024u; /* the used-block map covers 32 MB */
    r->fl_size = size;
    if (!size) {
        r->status |= PROBE_ST_FLASH_READ;
        return;
    }
    if (flash_read(api, 0u, 4u)) r->fl_tag0 = g_chunk[0];
    if (flash_read(api, 0x400u, 4u)) r->fl_tag400 = g_chunk[0];

    uint32_t n_ivt = 0u;
    for (uint32_t off = 0u; off < size; off += sizeof(g_chunk)) {
        if (!flash_read(api, off, sizeof(g_chunk))) {
            r->status |= PROBE_ST_FLASH_READ;
            break;
        }
        uint32_t blank = 1u;
        for (uint32_t w = 0; w < 32u; w++) {
            if (g_chunk[w] != 0xFFFFFFFFu) {
                blank = 0u;
                break;
            }
        }
        if (!blank) r->used[off >> 21] |= 1u << ((off >> 16) & 31u);
        /* An image vector table: tag 0xD1, length 0x0020 (big endian), version 0x40..0x43. */
        if ((off & 0x3FFu) == 0u && (g_chunk[0] & 0xFCFFFFFFu) == 0x402000D1u && n_ivt < PROBE_MAX_IVT) {
            volatile probe_ivt_t *iv = &r->ivt[n_ivt++];
            iv->off = off;
            iv->entry = g_chunk[1];
            iv->dcd = g_chunk[3];
            iv->boot_data = g_chunk[4];
            iv->self = g_chunk[5];
            iv->csf = g_chunk[6];
        }
        r->fl_read = off + sizeof(g_chunk);
    }
    /* Each table's boot data (image start and size), when it points inside the flash. */
    for (uint32_t i = 0; i < n_ivt; i++) {
        volatile probe_ivt_t *iv = &r->ivt[i];
        uint32_t bd = iv->off + (iv->boot_data - iv->self);
        if (iv->boot_data >= iv->self && bd + 8u <= size && flash_read(api, bd, 8u)) {
            iv->start = g_chunk[0];
            iv->size = g_chunk[1];
        }
    }
    /* Read-only DCD summary for the first IVT (only DCD length and SEMC_BR0 SDRAM size word;
     * zero raw DCD or firmware bytes are ever returned). */
    if (n_ivt > 0u) {
        volatile probe_ivt_t *iv = &r->ivt[0];
        if (iv->dcd != 0u && iv->dcd >= iv->self) {
            uint32_t dcd_off = iv->off + (iv->dcd - iv->self);
            if (dcd_off + 4u <= size && flash_read(api, dcd_off, 4u)) {
                const uint8_t *hdr = (const uint8_t *)g_chunk;
                if (hdr[0] == 0xD2u && hdr[3] == 0x41u) {
                    uint32_t dlen = ((uint32_t)hdr[1] << 8) | (uint32_t)hdr[2];
                    if (dlen >= 4u && dcd_off + dlen <= size) {
                        r->fl_dcd_len = dlen;
                        /* Walk big-endian DCD Write Data commands (tag 0xCC) looking only for SEMC_BR0 (0x402F0010). */
                        uint32_t pos = 4u;
                        while (pos + 4u <= dlen) {
                            if (!flash_read(api, dcd_off + pos, 4u)) break;
                            const uint8_t *ch = (const uint8_t *)g_chunk;
                            uint8_t ctag = ch[0];
                            uint32_t clen = ((uint32_t)ch[1] << 8) | (uint32_t)ch[2];
                            uint8_t cpar = ch[3];
                            if (clen < 4u || pos + clen > dlen) break;
                            if (ctag == 0xCCu && (cpar & 0x07u) == 4u) {
                                for (uint32_t p2 = 4u; p2 + 8u <= clen; p2 += 8u) {
                                    if (!flash_read(api, dcd_off + pos + p2, 8u)) break;
                                    const uint8_t *pair = (const uint8_t *)g_chunk;
                                    uint32_t addr = ((uint32_t)pair[0] << 24) | ((uint32_t)pair[1] << 16)
                                                  | ((uint32_t)pair[2] << 8)  | (uint32_t)pair[3];
                                    uint32_t val  = ((uint32_t)pair[4] << 24) | ((uint32_t)pair[5] << 16)
                                                  | ((uint32_t)pair[6] << 8)  | (uint32_t)pair[7];
                                    if (addr == 0x402F0010u) {
                                        r->fl_sdram_br0 = val;
                                    }
                                }
                            }
                            pos += clen;
                        }
                    }
                }
            }
        }
    }
    r->n_ivt = n_ivt;
}

/* ── main ───────────────────────────────────────────────────────────────────────── */

int main(void) {
    volatile probe_res_t *r = RES;
    zero(r, sizeof(probe_res_t));
    DEMCR |= 1u << 24;
    DWT_CTRL |= 1u;
    r->abi = PROBE_ABI;
    r->fw_version = PROBE_FW_VERSION;
    r->cpu_hz = measure_cpu_hz();

    volatile probe_ctrl_t *c = CTRL;
    uint32_t mode = c->mode;
    r->mode = mode;
    r->seq = c->seq;
    if (c->magic != PROBE_CTRL_MAGIC || c->abi != PROBE_ABI) {
        r->status |= PROBE_ST_BAD_CTRL;
    } else if (mode == PROBE_MODE_LISTEN) {
        if (!wdog_set(1u, 6u + c->window_ms / 1000u + 4u)) r->status |= PROBE_ST_NO_WATCHDOG;
        uint32_t watch[4], drive[4], fmask[4];
        for (uint32_t p = 0; p < 4u; p++) {
            watch[p] = c->watch[p];
            drive[p] = c->drive_hi[p];
            fmask[p] = c->rail_mask[p];
        }
        listen(c->window_ms, watch, c->adc_mask, drive, fmask, c->flags);
    } else if (mode == PROBE_MODE_FLASH) {
        if (!wdog_set(1u, 90u)) r->status |= PROBE_ST_NO_WATCHDOG;
        flash_layout();
    } else if (mode == PROBE_MODE_RAIL) {
        if (!wdog_set(1u, 55u)) r->status |= PROBE_ST_NO_WATCHDOG;
        uint32_t watch[4], drive[4], rmask[4];
        for (uint32_t p = 0; p < 4u; p++) {
            watch[p] = c->watch[p];
            drive[p] = c->drive_hi[p];
            rmask[p] = c->rail_mask[p];
        }
        rail_find(watch, c->adc_mask, drive, rmask, c->flags);
    } else {
        r->status |= PROBE_ST_BAD_CTRL;
    }
    c->magic = 0u; /* a stale control block never runs twice */
    __asm__ volatile("dsb" ::: "memory");
    r->magic = PROBE_RES_MAGIC;
    __asm__ volatile("dsb" ::: "memory");
    back_to_rom(r->cpu_hz);
    return 0;
}
