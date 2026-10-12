fn main() {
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
