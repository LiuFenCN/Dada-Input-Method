# -*- coding: utf-8 -*-
import io

# ============ 1. config.rs ============
p = r'F:\work\vswin\dadashurufa\ime-settings\src\config.rs'
d = io.open(p, encoding='utf-8', errors='ignore').read()

# 1a. AppState 加字段（在 theme_mode 后面）
old = '    // 外观增强\n    pub theme_mode: i32,'
new = '''    // 外观增强
    pub theme_mode: i32,
    // 日间/夜间自动切换（日出日落）
    pub theme_auto_switch: bool,
    pub day_scheme: String,
    pub night_scheme: String,
    pub location_lat: String,
    pub location_lng: String,'''
assert d.count(old) == 1, 'AppState anchor count=%d' % d.count(old)
d = d.replace(old, new, 1)

# 1b. 加注册表读取函数（在 theme_mode 函数后面）
# 先找 theme_mode 函数
old_fn = '''pub fn theme_mode() -> i32 {
    let v = reg_read_dword("ThemeMode", 2);
    if v > 2 {
        2
    } else {
        v as i32
    }
}'''
new_fn = '''pub fn theme_mode() -> i32 {
    reg_read_dword("ThemeMode", 2) as i32
}

// 日间/夜间自动切换（日出日落）
pub fn theme_auto_switch() -> bool {
    reg_read_dword("ThemeAutoSwitch", 0) != 0
}
pub fn day_scheme() -> String {
    reg_read_str("DayScheme", "dada_wechat")
}
pub fn night_scheme() -> String {
    reg_read_str("NightScheme", "dada_dark")
}
pub fn location_lat() -> String {
    reg_read_str("LocationLat", "23.1")
}
pub fn location_lng() -> String {
    reg_read_str("LocationLng", "114.4")
}'''
assert d.count(old_fn) == 1, 'theme_mode fn count=%d' % d.count(old_fn)
d = d.replace(old_fn, new_fn, 1)

# 1c. state() 里赋值（在 theme_mode 后面）
old_state = '        theme_mode: theme_mode(),'
new_state = '''        theme_mode: theme_mode(),
        theme_auto_switch: theme_auto_switch(),
        day_scheme: day_scheme(),
        night_scheme: night_scheme(),
        location_lat: location_lat(),
        location_lng: location_lng(),'''
assert d.count(old_state) == 1, 'state anchor count=%d' % d.count(old_state)
d = d.replace(old_state, new_state, 1)

# 1d. apply_extra 加参数（签名加 5 个参数）
old_sig = '''    sound_on: bool,
    wav: &str,
    keyviz_on: bool,
) -> bool {'''
new_sig = '''    sound_on: bool,
    wav: &str,
    keyviz_on: bool,
    auto_switch: bool,
    day_sch: &str,
    night_sch: &str,
    lat: &str,
    lng: &str,
) -> bool {'''
assert d.count(old_sig) == 1, 'apply_extra sig count=%d' % d.count(old_sig)
d = d.replace(old_sig, new_sig, 1)

# 1e. apply_extra 写入注册表（在 ok 赋值里加）
old_write = '''        & reg_write_str("SoundWav", wav);
    let _ = apply_keyviz(keyviz_on);'''
new_write = '''        & reg_write_str("SoundWav", wav)
        & reg_write_dword("ThemeAutoSwitch", if auto_switch { 1 } else { 0 })
        & reg_write_str("DayScheme", day_sch)
        & reg_write_str("NightScheme", night_sch)
        & reg_write_str("LocationLat", lat)
        & reg_write_str("LocationLng", lng);
    let _ = apply_keyviz(keyviz_on);'''
assert d.count(old_write) == 1, 'apply_extra write count=%d' % d.count(old_write)
d = d.replace(old_write, new_write, 1)

io.open(p, 'w', encoding='utf-8', errors='ignore').write(d)
print('config.rs patched')

# ============ 2. httpd.rs ============
p = r'F:\work\vswin\dadashurufa\ime-settings\src\httpd.rs'
d = io.open(p, encoding='utf-8', errors='ignore').read()

# 2a. ExtraReq 加字段（在 keyviz_enabled 后面）
old_req = '''    keyviz_enabled: Option<bool>,
    keyviz_position: Option<i32>,'''
new_req = '''    keyviz_enabled: Option<bool>,
    theme_auto_switch: Option<bool>,
    day_scheme: Option<String>,
    night_scheme: Option<String>,
    location_lat: Option<String>,
    location_lng: Option<String>,
    keyviz_position: Option<i32>,'''
assert d.count(old_req) == 1, 'ExtraReq count=%d' % d.count(old_req)
d = d.replace(old_req, new_req, 1)

# 2b. apply_extra 调用加参数（在 keyviz_enabled 后面）
old_call = '''                        x.keyviz_enabled.unwrap_or(st.keyviz_enabled),
                    ));'''
new_call = '''                        x.keyviz_enabled.unwrap_or(st.keyviz_enabled),
                        x.theme_auto_switch.unwrap_or(st.theme_auto_switch),
                        x.day_scheme.as_deref().unwrap_or(&st.day_scheme),
                        x.night_scheme.as_deref().unwrap_or(&st.night_scheme),
                        x.location_lat.as_deref().unwrap_or(&st.location_lat),
                        x.location_lng.as_deref().unwrap_or(&st.location_lng),
                    ));'''
assert d.count(old_call) == 1, 'apply_extra call count=%d' % d.count(old_call)
d = d.replace(old_call, new_call, 1)

io.open(p, 'w', encoding='utf-8', errors='ignore').write(d)
print('httpd.rs patched')

# ============ 3. types.ts ============
p = r'F:\work\vswin\dadashurufa\ime-settings\frontend\src\types.ts'
d = io.open(p, encoding='utf-8', errors='ignore').read()
old = '  theme_mode: number; // 0=浅色 1=深色 2=跟随系统'
new = '''  theme_mode: number; // 0=浅色 1=深色 2=跟随系统
  // 日间/夜间自动切换（日出日落）
  theme_auto_switch: boolean;
  day_scheme: string;
  night_scheme: string;
  location_lat: string;
  location_lng: string;'''
assert d.count(old) == 1, 'types.ts count=%d' % d.count(old)
d = d.replace(old, new, 1)
io.open(p, 'w', encoding='utf-8', errors='ignore').write(d)
print('types.ts patched')

# ============ 4. api.ts ============
p = r'F:\work\vswin\dadashurufa\ime-settings\frontend\src\lib\api.ts'
d = io.open(p, encoding='utf-8', errors='ignore').read()
old = '''    keyviz_enabled?: boolean;
    candidate_follow?: number;'''
new = '''    keyviz_enabled?: boolean;
    theme_auto_switch?: boolean;
    day_scheme?: string;
    night_scheme?: string;
    location_lat?: string;
    location_lng?: string;
    candidate_follow?: number;'''
assert d.count(old) == 1, 'api.ts count=%d' % d.count(old)
d = d.replace(old, new, 1)
io.open(p, 'w', encoding='utf-8', errors='ignore').write(d)
print('api.ts patched')

print('ALL SETTINGS FILES PATCHED')
