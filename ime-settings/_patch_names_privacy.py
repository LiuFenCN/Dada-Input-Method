# -*- coding: utf-8 -*-
import io

# ============ 1. config.rs 加 color_scheme_names() ============
p = r'F:\work\vswin\dadashurufa\ime-settings\src\config.rs'
d = io.open(p, encoding='utf-8', errors='ignore').read()

# 在 color_schemes() 函数后面加 color_scheme_names()
old = '''    let mut uniq: Vec<String> = Vec::new();
    for s in out {
        if !uniq.contains(&s) {
            uniq.push(s);
        }
    }
    uniq
}

/// 候选窗配色涉及的全部颜色字段'''
new = '''    let mut uniq: Vec<String> = Vec::new();
    for s in out {
        if !uniq.contains(&s) {
            uniq.push(s);
        }
    }
    uniq
}

/// 与 color_schemes() 一一对应的中文名称列表（从 weasel.yaml 的 name 字段读取）
pub fn color_scheme_names() -> Vec<String> {
    let ids = color_schemes();
    let root = load_yaml(&weasel_yaml());
    let mut name_map = std::collections::HashMap::new();
    if let Some(preset) = root.get("preset_color_schemes") {
        if let Some(m) = preset.as_mapping() {
            for (k, v) in m {
                if let (Value::String(id), Some(cmap)) = (k, v.as_mapping()) {
                    let name = match cmap.get(&Value::String("name".into())) {
                        Some(Value::String(n)) => n.clone(),
                        _ => id.clone(),
                    };
                    name_map.insert(id.clone(), name);
                }
            }
        }
    }
    ids.iter()
        .map(|id| name_map.get(id).cloned().unwrap_or_else(|| id.clone()))
        .collect()
}

/// 候选窗配色涉及的全部颜色字段'''
assert d.count(old) == 1, 'config anchor count=%d' % d.count(old)
d = d.replace(old, new, 1)

# AppState 加字段
old_as = '    pub color_schemes: Vec<String>,'
new_as = '''    pub color_schemes: Vec<String>,
    pub color_scheme_names: Vec<String>,'''
assert d.count(old_as) == 1, 'AppState count=%d' % d.count(old_as)
d = d.replace(old_as, new_as, 1)

# state() 赋值
old_st = '        color_schemes: color_schemes(),'
new_st = '''        color_schemes: color_schemes(),
        color_scheme_names: color_scheme_names(),'''
assert d.count(old_st) == 1, 'state count=%d' % d.count(old_st)
d = d.replace(old_st, new_st, 1)

io.open(p, 'w', encoding='utf-8', errors='ignore').write(d)
print('config.rs patched')

# ============ 2. types.ts ============
p = r'F:\work\vswin\dadashurufa\ime-settings\frontend\src\types.ts'
d = io.open(p, encoding='utf-8', errors='ignore').read()
old = '  color_schemes: string[];'
new = '''  color_schemes: string[];
  color_scheme_names: string[];'''
assert d.count(old) == 1, 'types count=%d' % d.count(old)
d = d.replace(old, new, 1)
io.open(p, 'w', encoding='utf-8', errors='ignore').write(d)
print('types.ts patched')

# ============ 3. AppearancePage.tsx：下拉用名称 + 经纬度密码框 ============
p = r'F:\work\vswin\dadashurufa\ime-settings\frontend\src\pages\AppearancePage.tsx'
d = io.open(p, encoding='utf-8', errors='ignore').read()

# 日间方案下拉：options 用 name 作 label
old_day = '''            <Select
              className="w-48"
              options={state.color_schemes.map((s) => ({ value: s, label: s }))}
              value={dayScheme}
              onChange={(e) => {
                setDayScheme(e.target.value);
                saveAutoTheme({ day_scheme: e.target.value });
              }}
            />'''
new_day = '''            <Select
              className="w-48"
              options={state.color_schemes.map((s, i) => ({ value: s, label: state.color_scheme_names[i] || s }))}
              value={dayScheme}
              onChange={(e) => {
                setDayScheme(e.target.value);
                saveAutoTheme({ day_scheme: e.target.value });
              }}
            />'''
assert d.count(old_day) == 1, 'day select count=%d' % d.count(old_day)
d = d.replace(old_day, new_day, 1)

# 夜间方案下拉
old_night = '''            <Select
              className="w-48"
              options={state.color_schemes.map((s) => ({ value: s, label: s }))}
              value={nightScheme}
              onChange={(e) => {
                setNightScheme(e.target.value);
                saveAutoTheme({ night_scheme: e.target.value });
              }}
            />'''
new_night = '''            <Select
              className="w-48"
              options={state.color_schemes.map((s, i) => ({ value: s, label: state.color_scheme_names[i] || s }))}
              value={nightScheme}
              onChange={(e) => {
                setNightScheme(e.target.value);
                saveAutoTheme({ night_scheme: e.target.value });
              }}
            />'''
assert d.count(old_night) == 1, 'night select count=%d' % d.count(old_night)
d = d.replace(old_night, new_night, 1)

# 纬度输入框改 password
old_lat = '''            <Input
              className="w-32 font-mono text-xs"
              value={lat}
              onChange={(e) => setLat(e.target.value)}
              onBlur={() => saveAutoTheme({ location_lat: lat })}
              onKeyDown={(e) => e.key === "Enter" && saveAutoTheme({ location_lat: lat })}
            />'''
new_lat = '''            <Input
              type="password"
              className="w-32 font-mono text-xs"
              value={lat}
              onChange={(e) => setLat(e.target.value)}
              onBlur={() => saveAutoTheme({ location_lat: lat })}
              onKeyDown={(e) => e.key === "Enter" && saveAutoTheme({ location_lat: lat })}
            />'''
assert d.count(old_lat) == 1, 'lat input count=%d' % d.count(old_lat)
d = d.replace(old_lat, new_lat, 1)

# 经度输入框改 password
old_lng = '''            <Input
              className="w-32 font-mono text-xs"
              value={lng}
              onChange={(e) => setLng(e.target.value)}
              onBlur={() => saveAutoTheme({ location_lng: lng })}
              onKeyDown={(e) => e.key === "Enter" && saveAutoTheme({ location_lng: lng })}
            />'''
new_lng = '''            <Input
              type="password"
              className="w-32 font-mono text-xs"
              value={lng}
              onChange={(e) => setLng(e.target.value)}
              onBlur={() => saveAutoTheme({ location_lng: lng })}
              onKeyDown={(e) => e.key === "Enter" && saveAutoTheme({ location_lng: lng })}
            />'''
assert d.count(old_lng) == 1, 'lng input count=%d' % d.count(old_lng)
d = d.replace(old_lng, new_lng, 1)

io.open(p, 'w', encoding='utf-8', errors='ignore').write(d)
print('AppearancePage.tsx patched')
print('ALL PATCHED')
