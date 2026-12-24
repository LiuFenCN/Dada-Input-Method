/*
 * 哒哒输入法 · IBus 1.5.35 Wayland IM 按键重复风暴守卫（LD_PRELOAD）
 *
 * 背景（2026-12-24 实测，KWin 6.8.4 + IBus 1.5.35 + wl_seat v10）：
 *   - KWin 对 wl_seat v10+ 的客户端使用“合成器侧按键重复”，并向输入法 grab
 *     发送 repeat_info(rate=0, delay=600) 表示“不要自己重复，我来发 repeated 事件”。
 *   - IBus 1.5.35 的 ibuswaylandim.c 收到 rate=0 后仍执行
 *     g_timeout_source_new(repeat_rate=0)，GLib 把 0ms 定时器当“立刻无限触发”，
 *     按住/轻点一个键都会在几十毫秒内灌入几十个重复按键。
 *   - 守卫只在 interval==0 时把 g_timeout_source_new 的间隔改成 1 小时：
 *     等于禁掉 IBus 自己的重复定时器；持续按键由 KWin 的 repeated 状态事件
 *     经 IBus 转发给引擎/应用，轻点仍只有一个事件。
 *
 * 仅由 dada-ibus-ui 包装脚本注入 ibus-ui-gtk3 进程，不影响其他程序。
 */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <stddef.h>
#include <stdint.h>

typedef struct _GSource GSource;
typedef GSource *(*g_timeout_source_new_fn)(uint32_t);

GSource *g_timeout_source_new(uint32_t interval)
{
    static g_timeout_source_new_fn real_fn = NULL;
    if (!real_fn)
        real_fn = (g_timeout_source_new_fn)dlsym(RTLD_NEXT, "g_timeout_source_new");
    if (interval == 0)
        interval = 3600000u;
    return real_fn(interval);
}