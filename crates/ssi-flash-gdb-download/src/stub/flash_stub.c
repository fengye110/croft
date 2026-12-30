/*
 * Cortex-M3 位置无关（PIC）DW_apb_ssi 高速 Flashloader Stub。
 *
 * 编译命令（要求入口位于偏移 0，零全局变量、零外部符号、纯位置无关 Thumb-2 机器码）：
 *   arm-none-eabi-gcc -mcpu=cortex-m3 -mthumb -Os -fPIC -nostdlib -fno-builtin \
 *       -ffreestanding -fno-stack-protector -Wl,-T,stub.ld -o flash_stub.elf flash_stub.c
 *   arm-none-eabi-objcopy -O binary flash_stub.elf flash_stub.bin
 *
 * 参数均由主机通过 stub_args_t 传入（包括参数化 ssi_base），绝不写死外设基址。
 * 所有硬件等待均带有限超时与错误诊断输出（args->out1），并保证 tSHSL CS 拉高间隔与内部重试。
 */

#include <stdint.h>

#define OP_NOP          0u
#define OP_PROGRAM      1u
#define OP_READ_TO_RAM  2u
#define OP_VERIFY_CRC32 3u

#define STUB_MAGIC      0x53545542u /* "STUB" */

#define ERR_WIP_TIMEOUT 1u
#define ERR_TX_TIMEOUT  0xE1u
#define ERR_RX_TIMEOUT  0xE2u
#define ERR_BUSY_TIMEOUT 0xE3u
#define ERR_BAD_OP      0xEEu

/* DW_apb_ssi 寄存器偏移 */
#define SSI_CTRLR0      0x00u
#define SSI_CTRLR1      0x04u
#define SSI_SSIENR      0x08u
#define SSI_SER         0x10u
#define SSI_BAUDR       0x14u
#define SSI_TXFTLR      0x18u
#define SSI_RXFTLR      0x1Cu
#define SSI_RXFLR       0x24u
#define SSI_SR          0x28u
#define SSI_IMR         0x2Cu
#define SSI_RISR        0x34u
#define SSI_ICR         0x48u
#define SSI_DR          0x60u
#define SSI_RX_DLY      0xF0u
#define SSI_SPI_CTRLR0  0xF4u

#define SR_BUSY         (1u << 0)
#define SR_TFE          (1u << 2)
#define SR_RFNE         (1u << 3)
#define SR_DCOL         (1u << 6)
#define RISR_ERR_MASK   ((1u << 1) | (1u << 3) | (1u << 5)) /* TXOI | RXOI | MSTI */

#define WAIT_LIMIT      500000u

typedef struct {
    uint32_t op;         /* 0=NOP, 1=PROGRAM, 2=READ_TO_RAM, 3=VERIFY_CRC32 */
    uint32_t ssi_base;   /* 参数化 SSI 控制器基址 */
    uint32_t ram_addr;   /* eSRAM 缓冲区地址 */
    uint32_t flash_addr; /* 24-bit Flash 起始地址 */
    uint32_t len;        /* 字节数 */
    uint32_t baudr_rw;   /* [15:0]=read_baudr, [31:16]=write_baudr */
    uint32_t mode_cfg;   /* [7:0]=read_cmd, [15:8]=read_lines, [23:16]=prog_cmd, [31:24]=prog_lines */
    uint32_t ctrl_cfg;   /* [7:0]=read_wait_cycles, [15:8]=rx_sample_delay, [23:16]=tx_depth, [31:24]=rx_depth */
    uint32_t out0;       /* 输出：NOP=STUB_MAGIC；CRC32=累计 CRC（调用前由主机初始化，返回最终值） */
    uint32_t out1;       /* 诊断输出：发生超时或硬件异常时记录 (SR << 16) | (RISR << 8) | RXFLR */
} stub_args_t;

static inline void w32(uint32_t base, uint32_t off, uint32_t v) {
    *(volatile uint32_t *)(base + off) = v;
}

static inline uint32_t r32(uint32_t base, uint32_t off) {
    return *(volatile uint32_t *)(base + off);
}

/* 保证 CS# 拉高最小保持时间 tSHSL (>= 50ns) 与 APB/SSI 跨时钟域同步稳定 */
static void ssi_cs_deselect_delay(void) {
    __asm__ volatile("dsb" ::: "memory");
    for (volatile uint32_t i = 0u; i < 16u; i++) {
        __asm__ volatile("nop");
    }
}

static inline uint32_t pack_diag(uint32_t base) {
    uint32_t sr = r32(base, SSI_SR) & 0xFFFFu;
    uint32_t risr = r32(base, SSI_RISR) & 0xFFu;
    uint32_t rxflr = r32(base, SSI_RXFLR) & 0xFFu;
    return (sr << 16) | (risr << 8) | rxflr;
}

static uint32_t ssi_wait_tx_idle(uint32_t base) {
    for (uint32_t n = 0u; n < WAIT_LIMIT; n++) {
        if ((r32(base, SSI_SR) & SR_TFE) != 0u) {
            for (uint32_t m = 0u; m < WAIT_LIMIT; m++) {
                if ((r32(base, SSI_SR) & SR_BUSY) == 0u) {
                    return 0u;
                }
            }
            return ERR_BUSY_TIMEOUT;
        }
    }
    return ERR_TX_TIMEOUT;
}

static uint32_t ssi_wait_not_busy(uint32_t base) {
    for (uint32_t m = 0u; m < WAIT_LIMIT; m++) {
        if ((r32(base, SSI_SR) & SR_BUSY) == 0u) {
            return 0u;
        }
    }
    return ERR_BUSY_TIMEOUT;
}

static void ssi_clear_rx(uint32_t base) {
    for (uint32_t n = 0u; n < 512u; n++) {
        if ((r32(base, SSI_SR) & SR_RFNE) == 0u) {
            break;
        }
        (void)r32(base, SSI_DR);
    }
}

static void ssi_end_xfer(uint32_t base) {
    w32(base, SSI_SER, 0u);
    w32(base, SSI_SSIENR, 0u);
    ssi_cs_deselect_delay();
}

static uint32_t ssi_fast_wren(uint32_t base) {
    w32(base, SSI_SSIENR, 0u);
    w32(base, SSI_CTRLR0, (7u << 16) | (1u << 8)); /* 8-bit TX-only */
    w32(base, SSI_SSIENR, 1u);
    w32(base, SSI_DR, 0x06u);
    w32(base, SSI_SER, 1u);
    uint32_t err = ssi_wait_tx_idle(base);
    ssi_end_xfer(base);
    return err;
}

static uint32_t ssi_wait_wip(uint32_t base) {
    w32(base, SSI_SSIENR, 0u);
    w32(base, SSI_CTRLR0, (7u << 16) | (3u << 8)); /* 8-bit EEPROM read */
    w32(base, SSI_CTRLR1, 0u);                     /* 1 frame */
    for (uint32_t tries = 0u; tries < 2000000u; tries++) {
        w32(base, SSI_SSIENR, 1u);
        w32(base, SSI_DR, 0x05u);
        w32(base, SSI_SER, 1u);
        uint32_t got = 0u;
        for (uint32_t n = 0u; n < WAIT_LIMIT; n++) {
            if ((r32(base, SSI_SR) & SR_RFNE) != 0u) {
                got = 1u;
                break;
            }
        }
        if (!got) {
            ssi_end_xfer(base);
            return ERR_RX_TIMEOUT;
        }
        uint32_t sr1 = r32(base, SSI_DR) & 0xFFu;
        uint32_t berr = ssi_wait_not_busy(base);
        ssi_end_xfer(base);
        if (berr != 0u) {
            return berr;
        }
        if ((sr1 & 1u) == 0u) {
            return 0u;
        }
    }
    return ERR_WIP_TIMEOUT;
}

/* 4-bit Nibble 查表计算标准 IEEE 802.3 CRC32（仅 64 字节常量表，较逐位循环提速 ~4x） */
static inline uint32_t crc32_byte(uint32_t crc, uint8_t b) {
    static const uint32_t tbl[16] = {
        0x00000000u, 0x1DB71064u, 0x3B6E20C8u, 0x26D930ACu,
        0x76DC4190u, 0x6B6B51F4u, 0x4DB26158u, 0x5005713Cu,
        0xEDB88320u, 0xF00F9344u, 0xD6D6A3E8u, 0xCB61B38Cu,
        0x9B64C2B0u, 0x86D3D2D4u, 0xA00AE278u, 0xBDBDF21Cu,
    };
    crc ^= (uint32_t)b;
    crc = (crc >> 4) ^ tbl[crc & 0x0Fu];
    crc = (crc >> 4) ^ tbl[crc & 0x0Fu];
    return crc;
}

static uint32_t do_program(stub_args_t *a) {
    uint32_t base = a->ssi_base;
    uint32_t write_baudr = (a->baudr_rw >> 16) & 0xFFFFu;
    uint32_t prog_cmd = (a->mode_cfg >> 16) & 0xFFu;
    uint32_t prog_lines = (a->mode_cfg >> 24) & 0xFFu;
    uint32_t tx_depth = (a->ctrl_cfg >> 16) & 0xFFu;
    uint32_t rx_depth = (a->ctrl_cfg >> 24) & 0xFFu;
    if (tx_depth < 5u) tx_depth = 5u;
    if (rx_depth < 3u) rx_depth = 3u;

    w32(base, SSI_SSIENR, 0u);
    w32(base, SSI_SER, 0u);
    w32(base, SSI_IMR, 0u);
    (void)r32(base, SSI_ICR);
    ssi_clear_rx(base);
    w32(base, SSI_BAUDR, write_baudr);
    w32(base, SSI_RX_DLY, 0u);
    w32(base, SSI_SPI_CTRLR0, (2u << 8) | (6u << 2)); /* 8-bit inst, 24-bit addr, 0 wait */
    w32(base, SSI_RXFTLR, rx_depth - 1u);
    w32(base, SSI_TXFTLR, 0u);
    w32(base, SSI_CTRLR1, 0u);

    const uint8_t *src = (const uint8_t *)(uintptr_t)a->ram_addr;
    uint32_t off = 0u;
    uint32_t len = a->len;
    uint32_t enhanced = (prog_lines == 4u || prog_lines == 2u) ? 1u : 0u;
    uint32_t spi_frf = (prog_lines == 4u) ? 2u : ((prog_lines == 2u) ? 1u : 0u);

    while (off < len) {
        uint32_t cur_addr = a->flash_addr + off;
        uint32_t page_rem = 256u - (cur_addr & 0xFFu);
        uint32_t page_len = len - off;
        if (page_len > page_rem) page_len = page_rem;

        /* 跳过全 0xFF 空白页 */
        uint32_t all_ff = 1u;
        for (uint32_t i = 0u; i < page_len; i++) {
            if (src[off + i] != 0xFFu) {
                all_ff = 0u;
                break;
            }
        }
        if (all_ff) {
            off += page_len;
            continue;
        }

        uint32_t need_frames = (enhanced ? 2u : 1u) + (page_len >> 2);
        if ((page_len & 3u) == 0u && need_frames <= tx_depth) {
            uint32_t err = ssi_fast_wren(base);
            if (err != 0u) {
                a->out1 = pack_diag(base);
                return err;
            }
            w32(base, SSI_SSIENR, 0u);
            w32(base, SSI_CTRLR0, (spi_frf << 21) | (31u << 16) | (1u << 8));
            w32(base, SSI_SSIENR, 1u);
            if (enhanced) {
                w32(base, SSI_DR, prog_cmd);
                w32(base, SSI_DR, cur_addr & 0x00FFFFFFu);
            } else {
                w32(base, SSI_DR, (prog_cmd << 24) | (cur_addr & 0x00FFFFFFu));
            }
            for (uint32_t i = 0u; i < page_len; i += 4u) {
                const uint8_t *p = &src[off + i];
                uint32_t w = ((uint32_t)p[0] << 24) | ((uint32_t)p[1] << 16) |
                             ((uint32_t)p[2] << 8) | (uint32_t)p[3];
                w32(base, SSI_DR, w);
            }
            w32(base, SSI_SER, 1u);
            err = ssi_wait_tx_idle(base);
            ssi_end_xfer(base);
            if (err != 0u) {
                a->out1 = pack_diag(base);
                return err;
            }
            err = ssi_wait_wip(base);
            if (err != 0u) {
                a->out1 = pack_diag(base);
                return err;
            }
        } else {
            /* 小 FIFO 或非 4 字节对齐：走 8-bit 帧单线 0x02 写入 */
            uint32_t max_sub = tx_depth - 4u;
            if (max_sub == 0u) max_sub = 1u;
            uint32_t sub = 0u;
            while (sub < page_len) {
                uint32_t sub_addr = cur_addr + sub;
                uint32_t sub_len = page_len - sub;
                if (sub_len > max_sub) sub_len = max_sub;

                uint32_t err = ssi_fast_wren(base);
                if (err != 0u) {
                    a->out1 = pack_diag(base);
                    return err;
                }
                w32(base, SSI_SSIENR, 0u);
                w32(base, SSI_CTRLR0, (7u << 16) | (1u << 8));
                w32(base, SSI_SSIENR, 1u);
                w32(base, SSI_DR, 0x02u);
                w32(base, SSI_DR, (sub_addr >> 16) & 0xFFu);
                w32(base, SSI_DR, (sub_addr >> 8) & 0xFFu);
                w32(base, SSI_DR, sub_addr & 0xFFu);
                for (uint32_t i = 0u; i < sub_len; i++) {
                    w32(base, SSI_DR, src[off + sub + i]);
                }
                w32(base, SSI_SER, 1u);
                err = ssi_wait_tx_idle(base);
                ssi_end_xfer(base);
                if (err != 0u) {
                    a->out1 = pack_diag(base);
                    return err;
                }
                err = ssi_wait_wip(base);
                if (err != 0u) {
                    a->out1 = pack_diag(base);
                    return err;
                }
                sub += sub_len;
            }
        }
        off += page_len;
    }

    ssi_end_xfer(base);
    return 0u;
}

static uint32_t do_read_or_crc(stub_args_t *a, uint32_t is_crc) {
    uint32_t base = a->ssi_base;
    uint32_t read_baudr = a->baudr_rw & 0xFFFFu;
    uint32_t read_cmd = a->mode_cfg & 0xFFu;
    uint32_t read_lines = (a->mode_cfg >> 8) & 0xFFu;
    uint32_t wait_cycles = a->ctrl_cfg & 0xFFu;
    uint32_t rsd = (a->ctrl_cfg >> 8) & 0xFFu;
    uint32_t rx_depth = (a->ctrl_cfg >> 24) & 0xFFu;
    if (rx_depth < 3u) rx_depth = 3u;

    uint8_t *dst = (uint8_t *)(uintptr_t)a->ram_addr;
    uint32_t crc = a->out0;
    uint32_t off = 0u;
    uint32_t len = a->len;

    w32(base, SSI_SSIENR, 0u);
    w32(base, SSI_SER, 0u);
    w32(base, SSI_IMR, 0u);
    (void)r32(base, SSI_ICR);
    ssi_clear_rx(base);
    w32(base, SSI_BAUDR, read_baudr);
    w32(base, SSI_RXFTLR, rx_depth - 1u);
    w32(base, SSI_TXFTLR, 0u);

    /* 4 线 / 2 线 32-bit 帧高速读主体（4 字节对齐部分） */
    if ((read_lines == 4u || read_lines == 2u) && len >= 4u) {
        uint32_t spi_frf = (read_lines == 4u) ? 2u : 1u;
        uint32_t aligned_len = len & ~3u;
        /* 严格限制单笔帧数 <= rx_depth - 1，物理级保证零 RX FIFO 溢出 */
        uint32_t max_words = rx_depth - 1u;
        if (max_words > 255u) max_words = 255u;

        w32(base, SSI_RX_DLY, rsd);
        w32(base, SSI_SPI_CTRLR0, ((wait_cycles & 0x1Fu) << 11) | (2u << 8) | (6u << 2));
        w32(base, SSI_CTRLR0, (spi_frf << 21) | (31u << 16) | (2u << 8)); /* RX-only 32-bit */

        while (off < aligned_len) {
            uint32_t cur_addr = a->flash_addr + off;
            uint32_t words = (aligned_len - off) >> 2;
            if (words > max_words) words = max_words;

            uint32_t chunk_ok = 0u;
            uint32_t last_err = 0u;
            for (uint32_t attempt = 0u; attempt < 3u; attempt++) {
                uint32_t crc_save = crc;
                uint32_t cur_off = off;

                w32(base, SSI_SSIENR, 0u);
                (void)r32(base, SSI_ICR);
                ssi_clear_rx(base);
                w32(base, SSI_CTRLR1, words - 1u);
                w32(base, SSI_SSIENR, 1u);
                w32(base, SSI_DR, read_cmd);
                w32(base, SSI_DR, cur_addr & 0x00FFFFFFu);
                w32(base, SSI_SER, 1u);

                last_err = 0u;
                for (uint32_t i = 0u; i < words; i++) {
                    uint32_t got = 0u;
                    for (uint32_t n = 0u; n < WAIT_LIMIT; n++) {
                        uint32_t sr = r32(base, SSI_SR);
                        if ((sr & SR_RFNE) != 0u) {
                            got = 1u;
                            break;
                        }
                        if ((sr & SR_DCOL) != 0u) {
                            break;
                        }
                    }
                    if (!got) {
                        last_err = ERR_RX_TIMEOUT;
                        a->out1 = pack_diag(base);
                        break;
                    }
                    uint32_t w = r32(base, SSI_DR);
                    uint8_t b0 = (uint8_t)(w >> 24);
                    uint8_t b1 = (uint8_t)(w >> 16);
                    uint8_t b2 = (uint8_t)(w >> 8);
                    uint8_t b3 = (uint8_t)(w);
                    if (is_crc) {
                        crc = crc32_byte(crc, b0);
                        crc = crc32_byte(crc, b1);
                        crc = crc32_byte(crc, b2);
                        crc = crc32_byte(crc, b3);
                    } else {
                        dst[cur_off] = b0;
                        dst[cur_off + 1u] = b1;
                        dst[cur_off + 2u] = b2;
                        dst[cur_off + 3u] = b3;
                    }
                    cur_off += 4u;
                }
                if (last_err == 0u) {
                    last_err = ssi_wait_not_busy(base);
                    if (last_err != 0u) {
                        a->out1 = pack_diag(base);
                    } else if ((r32(base, SSI_RISR) & RISR_ERR_MASK) != 0u) {
                        last_err = ERR_RX_TIMEOUT;
                        a->out1 = pack_diag(base);
                    }
                }
                ssi_end_xfer(base);
                if (last_err == 0u) {
                    off = cur_off;
                    chunk_ok = 1u;
                    break;
                }
                crc = crc_save;
                ssi_cs_deselect_delay();
            }
            if (!chunk_ok) {
                return last_err;
            }
        }
    }

    /* 单线 0x03 8-bit 帧读取（1 线模式全段，或 4/2 线尾部 0..3 字节零头） */
    if (off < len) {
        uint32_t max_bytes = rx_depth - 1u;
        if (max_bytes == 0u) max_bytes = 1u;
        w32(base, SSI_SSIENR, 0u);
        w32(base, SSI_RX_DLY, 0u);
        w32(base, SSI_SPI_CTRLR0, (2u << 8) | (6u << 2));
        w32(base, SSI_CTRLR0, (7u << 16) | (3u << 8)); /* 8-bit EEPROM read */

        while (off < len) {
            uint32_t cur_addr = a->flash_addr + off;
            uint32_t chunk = len - off;
            if (chunk > max_bytes) chunk = max_bytes;

            uint32_t chunk_ok = 0u;
            uint32_t last_err = 0u;
            for (uint32_t attempt = 0u; attempt < 3u; attempt++) {
                uint32_t crc_save = crc;
                uint32_t cur_off = off;

                w32(base, SSI_SSIENR, 0u);
                (void)r32(base, SSI_ICR);
                ssi_clear_rx(base);
                w32(base, SSI_CTRLR1, chunk - 1u);
                w32(base, SSI_SSIENR, 1u);
                w32(base, SSI_DR, 0x03u);
                w32(base, SSI_DR, (cur_addr >> 16) & 0xFFu);
                w32(base, SSI_DR, (cur_addr >> 8) & 0xFFu);
                w32(base, SSI_DR, cur_addr & 0xFFu);
                w32(base, SSI_SER, 1u);

                last_err = 0u;
                for (uint32_t i = 0u; i < chunk; i++) {
                    uint32_t got = 0u;
                    for (uint32_t n = 0u; n < WAIT_LIMIT; n++) {
                        if ((r32(base, SSI_SR) & SR_RFNE) != 0u) {
                            got = 1u;
                            break;
                        }
                    }
                    if (!got) {
                        last_err = ERR_RX_TIMEOUT;
                        a->out1 = pack_diag(base);
                        break;
                    }
                    uint8_t b = (uint8_t)(r32(base, SSI_DR) & 0xFFu);
                    if (is_crc) {
                        crc = crc32_byte(crc, b);
                    } else {
                        dst[cur_off] = b;
                    }
                    cur_off++;
                }
                if (last_err == 0u) {
                    last_err = ssi_wait_not_busy(base);
                    if (last_err != 0u) {
                        a->out1 = pack_diag(base);
                    }
                }
                ssi_end_xfer(base);
                if (last_err == 0u) {
                    off = cur_off;
                    chunk_ok = 1u;
                    break;
                }
                crc = crc_save;
                ssi_cs_deselect_delay();
            }
            if (!chunk_ok) {
                return last_err;
            }
        }
    }

    ssi_end_xfer(base);
    if (is_crc) {
        a->out0 = crc;
    }
    return 0u;
}

__attribute__((used, noinline))
static uint32_t stub_dispatch(stub_args_t *a) {
    a->out1 = 0u;
    switch (a->op) {
        case OP_NOP:
            a->out0 = STUB_MAGIC;
            return 0u;
        case OP_PROGRAM:
            return do_program(a);
        case OP_READ_TO_RAM:
            return do_read_or_crc(a, 0u);
        case OP_VERIFY_CRC32:
            return do_read_or_crc(a, 1u);
        default:
            return ERR_BAD_OP;
    }
}

/* 入口固定放置在偏移 0：关闭中断 -> 调用分发 -> 结果留在 r0 -> BKPT #0 停机 */
__attribute__((section(".text.entry"), naked))
void stub_entry(stub_args_t *a) {
    __asm__ volatile(
        "cpsid i\n"
        "bl stub_dispatch\n"
        "bkpt #0\n"
        "b .\n"
    );
    (void)a;
}
