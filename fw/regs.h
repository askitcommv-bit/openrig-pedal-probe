/* The i.MX RT1061 registers the probe touches, by address (i.MX RT1060 Reference Manual). */
#ifndef PROBE_REGS_H
#define PROBE_REGS_H

#include <stdint.h>

#define REG32(a) (*(volatile uint32_t *)(a))

/* Cortex-M7 core */
#define DEMCR        REG32(0xE000EDFCu)
#define DWT_CTRL     REG32(0xE0001000u)
#define DWT_CYCCNT   REG32(0xE0001004u)
#define SYST_CSR     REG32(0xE000E010u)
#define SYST_RVR     REG32(0xE000E014u)
#define SYST_CVR     REG32(0xE000E018u)
#define SCB_CCR      REG32(0xE000ED14u)
#define SCB_CCSIDR   REG32(0xE000ED80u)
#define SCB_CSSELR   REG32(0xE000ED84u)
#define SCB_DCCSW    REG32(0xE000EF6Cu)

/* Clock gates */
#define CCM_CCGR0    REG32(0x400FC068u)
#define CCM_CCGR1    REG32(0x400FC06Cu)
#define CCM_CCGR2    REG32(0x400FC070u)
#define CCM_CCGR3    REG32(0x400FC074u)
#define CCM_CCGR5    REG32(0x400FC07Cu)
#define CCM_CCGR6    REG32(0x400FC080u)
#define CCM_CSCMR1   REG32(0x400FC01Cu)

/* Strictly read-only SNVS / GPIO5 status registers (NEVER write IOMUXC_SNVS or PMIC control!) */
#define GPIO5_PSR    REG32(0x400C0008u) /* bits 0..2: WAKEUP, PMIC_ON_REQ, PMIC_STBY_REQ */
#define SNVS_HPSR    REG32(0x400D4014u) /* bit 6: debounced ONOFF button state (BTN) */

/* USB1 OTG controller (used to cleanly detach D+ before re-entering ROM SDP) */
#define USB1_USBCMD    REG32(0x402E0140u)
#define USB_USBCMD_RS  (1u << 0)

/* Pads: mux registers run EMC_00..41, AD_B0_00..15, AD_B1_00..15, B0_00..15, B1_00..15,
 * SD_B0_00..05, SD_B1_00..11 from 0x401F8014; each pad's settings register is 0x1F0 above. */
#define IOMUXC_BASE      0x401F8000u
#define MUX_EMC(n)       (IOMUXC_BASE + 0x014u + 4u * (n))
#define MUX_AD_B0(n)     (IOMUXC_BASE + 0x0BCu + 4u * (n))
#define MUX_AD_B1(n)     (IOMUXC_BASE + 0x0FCu + 4u * (n))
#define MUX_B0(n)        (IOMUXC_BASE + 0x13Cu + 4u * (n))
#define MUX_B1(n)        (IOMUXC_BASE + 0x17Cu + 4u * (n))
#define MUX_SD_B0(n)     (IOMUXC_BASE + 0x1BCu + 4u * (n))
#define MUX_SD_B1(n)     (IOMUXC_BASE + 0x1D4u + 4u * (n))
#define PAD_OF(mux)      ((mux) + 0x1F0u)
#define MUX_ALT5_GPIO    5u

/* GPR26..29 route GPIO1..4 pads to the fast GPIO6..9 */
#define GPR26        REG32(0x400AC068u)
#define GPR27        REG32(0x400AC06Cu)
#define GPR28        REG32(0x400AC070u)
#define GPR29        REG32(0x400AC074u)

/* Fast GPIO6..9 (DR +0, GDIR +4, PSR +8) */
#define FGPIO_BASE(p)  (0x42000000u + 0x4000u * (p))
#define FGPIO_DR(p)    REG32(FGPIO_BASE(p) + 0x0u)
#define FGPIO_GDIR(p)  REG32(FGPIO_BASE(p) + 0x4u)
#define FGPIO_PSR(p)   REG32(FGPIO_BASE(p) + 0x8u)

/* ADC1 / ADC2 */
#define ADC1_BASE    0x400C4000u
#define ADC2_BASE    0x400C8000u
#define ADC_HC0(b)   REG32((b) + 0x00u)
#define ADC_HS(b)    REG32((b) + 0x20u)
#define ADC_R0(b)    REG32((b) + 0x24u)
#define ADC_CFG(b)   REG32((b) + 0x44u)
#define ADC_GC(b)    REG32((b) + 0x48u)

/* RTWDOG (WDOG3) */
#define WDOG3_CS     REG32(0x400BC000u)
#define WDOG3_CNT    REG32(0x400BC004u)
#define WDOG3_TOVAL  REG32(0x400BC008u)

#endif
