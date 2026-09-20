# -*- coding: utf-8 -*-
import io

# ============ 1. config.rs 加 geo_locate() ============
p = r'F:\work\vswin\dadashurufa\ime-settings\src\config.rs'
d = io.open(p, encoding='utf-8', errors='ignore').read()

# 在 location_lng() 函数后面加 geo_locate()
old = '''pub fn location_lng() -> String {
    reg_read_str("LocationLng", "114.4")
}'''
new = '''pub fn location_lng() -> String {
    reg_read_str("LocationLng", "114.4")
}

/// 通过 IP 定位自动获取经纬度（调用 ip-api.com，系统 curl.exe）
pub fn geo_locate() -> Option<(String, String)> {
    let out = std::process::Command::new("curl.exe")
        .args(["-s", "--max-time", "5", "http://ip-api.com/json/?fields=lat,lon"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout);
    let v: serde_json::Value = serde_json::from_str(&s).ok()?;
    let lat = v.get("lat")?.as_f64()?;
    let lon = v.get("lon")?.as_f64()?;
    Some((format!("{:.4}", lat), format!("{:.4}", lon)))
}'''
assert d.count(old) == 1, 'config anchor count=%d' % d.count(old)
d = d.replace(old, new, 1)
io.open(p, 'w', encoding='utf-8', errors='ignore').write(d)
print('config.rs patched')

# ============ 2. httpd.rs 加 GET /api/geolocate ============
p = r'F:\work\vswin\dadashurufa\ime-settings\src\httpd.rs'
d = io.open(p, encoding='utf-8', errors='ignore').read()

# 找一个 GET 路由作为锚点，在它前面加 geolocate
# 找 (Method::Get, "/api/state")
old = '''        (Method::Get, "/api/state") => {
            let st = config::state();'''
new = '''        (Method::Get, "/api/geolocate") => {
            match config::geo_locate() {
                Some((lat, lng)) => ok_resp(serde_json::json!({"lat": lat, "lng": lng})),
                None => fail_resp(502, "定位失败，请检查网络"),
            }
        }
        (Method::Get, "/api/state") => {
            let st = config::state();'''
assert d.count(old) == 1, 'httpd anchor count=%d' % d.count(old)
d = d.replace(old, new, 1)
io.open(p, 'w', encoding='utf-8', errors='ignore').write(d)
print('httpd.rs patched')

# ============ 3. api.ts 加 geolocate ============
p = r'F:\work\vswin\dadashurufa\ime-settings\frontend\src\lib\api.ts'
d = io.open(p, encoding='utf-8', errors='ignore').read()

# 在 state 函数后面加 geolocate
old = '''  state: () => request<AppState>("/api/state"),'''
new = '''  state: () => request<AppState>("/api/state"),
  geolocate: () => request<{ lat: string; lng: string }>("/api/geolocate"),'''
assert d.count(old) == 1, 'api anchor count=%d' % d.count(old)
d = d.replace(old, new, 1)
io.open(p, 'w', encoding='utf-8', errors='ignore').write(d)
print('api.ts patched')

# ============ 4. AppearancePage 加自动获取按钮 ============
p = r'F:\work\vswin\dadashurufa\ime-settings\frontend\src\pages\AppearancePage.tsx'
d = io.open(p, encoding='utf-8', errors='ignore').read()

# 纬度行：在 Input 后面加按钮
old_lat = '''          <Row title="纬度" desc="用于计算日出日落（如惠州 23.1）">
            <Input
              type="password"
              className="w-32 font-mono text-xs"
              value={lat}
              onChange={(e) => setLat(e.target.value)}
              onBlur={() => saveAutoTheme({ location_lat: lat })}
              onKeyDown={(e) => e.key === "Enter" && saveAutoTheme({ location_lat: lat })}
            />
          </Row>'''
new_lat = '''          <Row title="纬度" desc="用于计算日出日落">
            <div className="flex items-center gap-2">
              <Input
                type="password"
                className="w-32 font-mono text-xs"
                value={lat}
                onChange={(e) => setLat(e.target.value)}
                onBlur={() => saveAutoTheme({ location_lat: lat })}
                onKeyDown={(e) => e.key === "Enter" && saveAutoTheme({ location_lat: lat })}
              />
              <button
                className="text-xs px-2 py-1 rounded bg-zinc-700 hover:bg-zinc-600 text-zinc-200"
                onClick={async () => {
                  try {
                    const r = await api.geolocate();
                    setLat(r.lat);
                    setLng(r.lng);
                    saveAutoTheme({ location_lat: r.lat, location_lng: r.lng });
                  } catch {
                    alert("定位失败，请检查网络");
                  }
                }}
              >
                自动获取
              </button>
            </div>
          </Row>'''
assert d.count(old_lat) == 1, 'lat row count=%d' % d.count(old_lat)
d = d.replace(old_lat, new_lat, 1)

# 经度行：去掉 desc 里的具体城市示例，保持简洁
old_lng = '''          <Row title="经度" desc="用于计算日出日落（如惠州 114.4）">'''
new_lng = '''          <Row title="经度" desc="用于计算日出日落">'''
assert d.count(old_lng) == 1, 'lng row count=%d' % d.count(old_lng)
d = d.replace(old_lng, new_lng, 1)

io.open(p, 'w', encoding='utf-8', errors='ignore').write(d)
print('AppearancePage.tsx patched')
print('ALL PATCHED')
