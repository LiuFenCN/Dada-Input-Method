fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as i64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    (y + if m <= 2 { 1 } else { 0 }, m as u32, d as u32)
}

fn main() {
    // 故意指向不存在的文件：强制 cargo 每次构建都重跑 build.rs，
    // 否则旧 DLL 未重链时 DADA_BUILD_STAMP 会停留在几小时前，tooltip 看起来像没更新。
    println!("cargo:rerun-if-changed=build-stamp.always-rerun");
    // 每次构建注入真实构建时间（北京时间 UTC+8）。语言栏 tooltip 只显示短版本，
    // 鼠标悬停即可确认已加载的 DLL 是否是新构建，避免“版本号一直不变”。
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
        + 8 * 3600;
    let days = (secs / 86400) as i64;
    let rem = secs % 86400;
    let (y, m, d) = civil_from_days(days);
    println!(
        "cargo:rustc-env=DADA_BUILD_STAMP={:04}-{:02}-{:02} {:02}:{:02}",
        y,
        m,
        d,
        rem / 3600,
        (rem % 3600) / 60
    );

    let mut res = winresource::WindowsResource::new();
    // v90: 语言 Profile 的 IconFile 指向本 DLL（IconIndex=0），
    // 任务栏输入指示器从 DLL 提取静态图标；此前 DLL 无任何图标资源，
    // 提取失败导致任务栏不渲染（weasel.dll 内嵌 IDI_ZH 同机制）。
    // 【v195 修正】这里嵌的是 **DLL 资源图标 = 输入法品牌图标**，
    // 必须用「哒」而不是随中/英变化的状态图标。
    // 之前错写成 assets/dada_zh.ico（中英切换的「中/英」图标），
    // 导致「输入法图标」位置永远显示「中」。
    res.set_icon("assets/dada_ime.ico");
    res.compile().expect("embed icon resource into dada_tsf.dll");
}