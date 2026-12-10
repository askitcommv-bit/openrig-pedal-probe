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

static void back_to_rom(void) {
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

/* ── listen ─────────────────────────────────────────────────────────────────────── */

static uint32_t g_last[PROBE_PINS];

static void listen(uint32_t window_ms, const uint32_t watch[4], uint32_t adc_mask, const uint32_t drive_hi[4]) {
    volatile probe_res_t *r = RES;
    uint32_t m[4], d[4];
    for (uint32_t p = 0; p < 4u; p++) {
        d[p] = safe_mask(p, drive_hi[p]); /* a driven pad is never also listened to */
        m[p] = safe_mask(p, watch[p]) & ~d[p];
    }
    pads_to_inputs(m, d);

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

    /* Let a driven rail settle, then start. */
    uint32_t settle = DWT_CYCCNT;
    while ((uint32_t)(DWT_CYCCNT - settle) < (r->cpu_hz / 50u)) {} /* 20 ms */

    if (window_ms > 6000u) window_ms = 6000u;
    uint32_t win = (r->cpu_hz / 1000u) * window_ms; /* < 2^32 up to 700 MHz x 6 s */
    r->window_cycles = win;

    uint32_t prev[4];
    for (uint32_t p = 0; p < 4u; p++) {
        prev[p] = FGPIO_PSR(p) & m[p];
        r->init[p] = prev[p];
    }
    uint32_t n_log = 0u, dropped = 0u, polls = 0u, adc_rounds = 0u;
    uint32_t adc_ch = 0u, adc_busy = 0u;
    uint32_t adc_gap = r->cpu_hz / 20000u; /* one ADC step every 50 us */
    uint32_t start = DWT_CYCCNT;
    uint32_t next_adc = start;
    for (uint32_t i = 0; i < PROBE_PINS; i++) g_last[i] = start;

    for (;;) {
        uint32_t v[4];
        v[0] = FGPIO_PSR(0) & m[0];
        v[1] = FGPIO_PSR(1) & m[1];
        v[2] = FGPIO_PSR(2) & m[2];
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
        uint32_t watch[4], drive[4];
        for (uint32_t p = 0; p < 4u; p++) {
            watch[p] = c->watch[p];
            drive[p] = c->drive_hi[p];
        }
        listen(c->window_ms, watch, c->adc_mask, drive);
    } else if (mode == PROBE_MODE_FLASH) {
        if (!wdog_set(1u, 90u)) r->status |= PROBE_ST_NO_WATCHDOG;
        flash_layout();
    } else {
        r->status |= PROBE_ST_BAD_CTRL;
    }
    c->magic = 0u; /* a stale control block never runs twice */
    __asm__ volatile("dsb" ::: "memory");
    r->magic = PROBE_RES_MAGIC;
    __asm__ volatile("dsb" ::: "memory");
    back_to_rom();
    return 0;
}
