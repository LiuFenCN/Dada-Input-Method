from PIL import Image, ImageDraw, ImageFont
import os
import sys

SRC = os.environ.get("DADA_ICON_SRC", os.path.join(os.path.expanduser("~"), "Downloads", "dadashuruicon.png"))
if not os.path.exists(SRC):
    print("ERROR: 找不到源图标文件:", SRC)
    sys.exit(1)

WEASEL_RES = r"F:\work\vswin\dadashurufa\weasel\resource"
TAURI_ICONS = r"F:\work\vswin\dadashurufa\ime-settings\src-tauri\icons"
ANDROID_RES = r"F:\work\vswin\dadashurufa\dadaime\dadaime-sdk\src\main\res"

img = Image.open(SRC).convert("RGBA")
print(f"Load OK: {img.size}, mode={img.mode}")

# 1. Windows 托盘 ICO (weasel.ico)
os.makedirs(WEASEL_RES, exist_ok=True)
out_ico = os.path.join(WEASEL_RES, "weasel.ico")
ico_sizes_list = [(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)]
ico_imgs = [img.resize(s, Image.LANCZOS) for s in ico_sizes_list]
ico_imgs[0].save(out_ico, format="ICO", sizes=[(s, s) for s in [16, 24, 32, 48, 64, 128, 256]])
print(f"[OK] Windows托盘 weasel.ico: {out_ico}")

# 辅助函数：生成纯文字图标（无背景图）
def _create_text_icon(text, color, sizes):
    """生成纯文字图标（透明背景 + 居中文字）"""
    imgs = []
    for s in sizes:
        canvas = Image.new("RGBA", (s, s), (0, 0, 0, 0))
        draw = ImageDraw.Draw(canvas)
        # 字体大小约为图标尺寸的 75%（增大比例使托盘图标文字更清晰）
        font_size = max(8, int(s * 0.75))
        try:
            font = ImageFont.truetype("C:\\Windows\\Fonts\\msyhbd.ttc", font_size)
        except:
            try:
                font = ImageFont.truetype("C:\\Windows\\Fonts\\segoeui.ttf", font_size)
            except:
                font = ImageFont.load_default()
        # 居中绘制文字
        bbox = draw.textbbox((0, 0), text, font=font)
        tw = bbox[2] - bbox[0]
        th = bbox[3] - bbox[1]
        x = (s - tw) // 2 - bbox[0]
        y = (s - th) // 2 - bbox[1]
        draw.text((x, y), text, font=font, fill=color)
        imgs.append(canvas)
    return imgs

# 辅助函数：在图标上叠加文字
def _overlay_text(base_img, text, color):
    """在 base_img 右下角叠加文字标记，用于区分中/英状态"""
    w, h = base_img.size
    overlay = base_img.copy()
    draw = ImageDraw.Draw(overlay)
    # 根据图标大小选择字体大小
    font_size = max(8, min(w // 3, h // 3))
    try:
        font = ImageFont.truetype("C:\\Windows\\Fonts\\msyhbd.ttc", font_size)
    except:
        try:
            font = ImageFont.truetype("C:\\Windows\\Fonts\\segoeui.ttf", font_size)
        except:
            font = ImageFont.load_default()
    # 文字位置：右下角
    bbox = draw.textbbox((0, 0), text, font=font)
    tw = bbox[2] - bbox[0]
    th = bbox[3] - bbox[1]
    x = w - tw - 2
    y = h - th - 2
    # 先画半透明背景矩形
    draw.rectangle([x-1, y-1, x+tw+1, y+th+1], fill=(0, 0, 0, 160))
    draw.text((x, y), text, font=font, fill=color)
    return overlay

# 纯文字图标（中/英切换用，无背景图片）
# 32x32 排首位，确保 LoadImageW(0,0) 默认加载较大尺寸
ico_sizes = [32, 16, 24, 48, 64, 128]
zh_imgs = _create_text_icon("中", (0, 200, 83, 255), ico_sizes)
zh_imgs[0].save(os.path.join(WEASEL_RES, "zh.ico"), format="ICO", sizes=[(s, s) for s in ico_sizes])
print(f"[OK] zh.ico → 纯文字「中」绿色")

en_imgs = _create_text_icon("EN", (100, 180, 255, 255), ico_sizes)
en_imgs[0].save(os.path.join(WEASEL_RES, "en.ico"), format="ICO", sizes=[(s, s) for s in ico_sizes])
print(f"[OK] en.ico → 纯文字「EN」蓝色")

# 叠加文字图标（reload/full/half 在 app 图标上叠加符号）
overlay_icons = {
    "reload.ico": ("⟳", (255, 180, 0, 255)),
    "full.ico": ("●", (200, 200, 200, 255)),
    "half.ico": ("○", (180, 180, 180, 255)),
}
for name, (text, color) in overlay_icons.items():
    p = os.path.join(WEASEL_RES, name)
    marked_imgs = []
    for s in ico_sizes:
        resized = img.resize((s, s), Image.LANCZOS)
        marked = _overlay_text(resized, text, color)
        marked_imgs.append(marked)
    marked_imgs[0].save(p, format="ICO", sizes=[(s, s) for s in ico_sizes])
    print(f"[OK] {name} (overlay={text})")

# 安装程序图标：使用源图片 dadashuruicon.png 生成（不是文字图标）
da_sizes = [16, 24, 32, 48, 64, 128, 256]
da_imgs = [img.resize((s, s), Image.LANCZOS) for s in da_sizes]
da_imgs[0].save(os.path.join(WEASEL_RES, "da.ico"), format="ICO", sizes=[(s, s) for s in da_sizes])
print(f"[OK] da.ico → 使用源图片 {os.path.basename(SRC)} (安装程序用)")

# 复制图标到 output 目录（供 NSIS 安装脚本使用）
OUTPUT_DIR = r"F:\work\vswin\dadashurufa\weasel\output"
os.makedirs(OUTPUT_DIR, exist_ok=True)
for name in ["weasel.ico", "zh.ico", "en.ico", "da.ico", "reload.ico", "full.ico", "half.ico"]:
    src = os.path.join(WEASEL_RES, name)
    dst = os.path.join(OUTPUT_DIR, name)
    if os.path.exists(src):
        import shutil
        shutil.copy2(src, dst)
        print(f"[OK] 复制 {name} → output")

print("[OK] Windows资源 zh/en/reload/full/half/da.ico 全部生成完成")

# 2. Android mipmap
ANDROID_SIZES = {
    "mipmap-mdpi": 48,
    "mipmap-hdpi": 72,
    "mipmap-xhdpi": 96,
    "mipmap-xxhdpi": 144,
    "mipmap-xxxhdpi": 192,
}
for folder, sz in ANDROID_SIZES.items():
    d = os.path.join(ANDROID_RES, folder)
    os.makedirs(d, exist_ok=True)
    resized = img.resize((sz, sz), Image.LANCZOS)
    for fn in ["ic_launcher.png", "ic_launcher_round.png", "ic_launcher_foreground.png"]:
        o = os.path.join(d, fn)
        resized.save(o, format="PNG", optimize=True)
print(f"[OK] Android mipmap 5分辨率 3文件: {ANDROID_RES}")

# 3. Tauri icons
os.makedirs(TAURI_ICONS, exist_ok=True)
TAURI_SQ = [(30, "Square30x30Logo.png"),
            (44, "Square44x44Logo.png"),
            (50, "Square50x50Logo.png"),
            (71, "Square71x71Logo.png"),
            (89, "Square89x89Logo.png"),
            (107, "Square107x107Logo.png"),
            (142, "Square142x142Logo.png"),
            (150, "Square150x150Logo.png"),
            (284, "Square284x284Logo.png"),
            (310, "Square310x310Logo.png"),
            (50, "StoreLogo.png"),
            (32, "32x32.png"),
            (64, "64x64.png"),
            (128, "128x128.png"),
            (256, "128x128@2x.png"),
            (512, "icon.png")]
for sz, fn in TAURI_SQ:
    o = os.path.join(TAURI_ICONS, fn)
    img.resize((sz, sz), Image.LANCZOS).save(o, format="PNG", optimize=True)
# tauri icon.ico
tauri_ico = os.path.join(TAURI_ICONS, "icon.ico")
ico_imgs[0].save(tauri_ico, format="ICO", sizes=[(s, s) for s in [16, 24, 32, 48, 64, 128, 256]])
print(f"[OK] Tauri icons ({len(TAURI_SQ)+1} 项): {TAURI_ICONS}")

# 4. Tauri Android mipmap (src-tauri/icons/android)
ANDROID_TAURI = os.path.join(TAURI_ICONS, "android")
os.makedirs(os.path.join(ANDROID_TAURI, "mipmap-anydpi-v26"), exist_ok=True)
for folder, sz in ANDROID_SIZES.items():
    d = os.path.join(ANDROID_TAURI, folder)
    os.makedirs(d, exist_ok=True)
    resized = img.resize((sz, sz), Image.LANCZOS)
    for fn in ["ic_launcher.png", "ic_launcher_round.png", "ic_launcher_foreground.png"]:
        resized.save(os.path.join(d, fn), format="PNG", optimize=True)
# Tauri iOS
IOS = os.path.join(TAURI_ICONS, "ios")
os.makedirs(IOS, exist_ok=True)
IOS_SIZES = [20, 29, 40, 60, 76, 83.5, 1024]
for s in IOS_SIZES:
    for scale in [1, 2, 3]:
        if abs(s - 76) < 0.01 and scale == 3: continue
        if abs(s - 83.5) < 0.01 and scale != 2: continue
        if s == 1024 and scale != 1: continue
        px = int(round(s * scale))
        name = f"AppIcon-{int(s)}x{int(s)}@{scale}x.png" if scale > 1 else f"AppIcon-{int(s)}x{int(s)}.png"
        if abs(s - 83.5) < 0.01: name = f"AppIcon-83.5x83.5@{scale}x.png"
        if s == 1024: name = "AppIcon-512@2x.png"
        img.resize((px, px), Image.LANCZOS).save(os.path.join(IOS, name), format="PNG", optimize=True)
print(f"[OK] Tauri Android/iOS AppIcon: {ANDROID_TAURI} / {IOS}")
print("\n✅ 所有图标转换完成！")