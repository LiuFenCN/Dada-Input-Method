# -*- coding: utf-8 -*-
import io

p = r'F:\work\vswin\dadashurufa\ime-settings\frontend\src\pages\AppearancePage.tsx'
d = io.open(p, encoding='utf-8', errors='ignore').read()

# 1. 加 state 变量（在 sound_wav 后面）
old_state = '''  const [soundOn, setSoundOn] = useState(state.sound_enabled);
  const [wav, setWav] = useState(state.sound_wav);'''
new_state = '''  const [soundOn, setSoundOn] = useState(state.sound_enabled);
  const [wav, setWav] = useState(state.sound_wav);
  // 日间/夜间自动切换
  const [autoSwitch, setAutoSwitch] = useState(state.theme_auto_switch);
  const [dayScheme, setDayScheme] = useState(state.day_scheme);
  const [nightScheme, setNightScheme] = useState(state.night_scheme);
  const [lat, setLat] = useState(state.location_lat);
  const [lng, setLng] = useState(state.location_lng);'''
assert d.count(old_state) == 1, 'state count=%d' % d.count(old_state)
d = d.replace(old_state, new_state, 1)

# 2. 加保存函数（在 saveFollow 后面）
old_save = '''  const saveFollow = (v: number) => {
    setCandidateFollow(v);
    api.extra({ candidate_follow: v }).then(flash).catch(() => flash());
  };'''
new_save = '''  const saveFollow = (v: number) => {
    setCandidateFollow(v);
    api.extra({ candidate_follow: v }).then(flash).catch(() => flash());
  };

  const saveAutoTheme = (patch: Parameters<typeof api.extra>[0]) => {
    api.extra(patch).then(flash).catch(() => flash());
  };'''
assert d.count(old_save) == 1, 'save count=%d' % d.count(old_save)
d = d.replace(old_save, new_save, 1)

# 3. 加 UI 卡片（在"主题模式"卡片后面，"候选窗"卡片前面）
old_card = '''      </CollapsibleCard>

      <CollapsibleCard title={'候选窗'} desc={'候选词窗口的布局与外观'}>'''
new_card = '''      </CollapsibleCard>

      <CollapsibleCard title={'日间/夜间配色'} desc={'随日出日落自动切换配色方案'}>
        <CardContent className="divide-y">
          <Row title="日出日落自动切换" desc="开启后根据经纬度计算当日日出日落时间，自动切换日间/夜间配色">
            <Switch
              checked={autoSwitch}
              onCheckedChange={(v) => {
                setAutoSwitch(v);
                saveAutoTheme({ theme_auto_switch: v });
              }}
            />
          </Row>
          <Row title="日间配色方案" desc="日出后至日落前使用">
            <Select
              className="w-48"
              options={state.color_schemes.map((s) => ({ value: s, label: s }))}
              value={dayScheme}
              onChange={(e) => {
                setDayScheme(e.target.value);
                saveAutoTheme({ day_scheme: e.target.value });
              }}
            />
          </Row>
          <Row title="夜间配色方案" desc="日落后至日出前使用">
            <Select
              className="w-48"
              options={state.color_schemes.map((s) => ({ value: s, label: s }))}
              value={nightScheme}
              onChange={(e) => {
                setNightScheme(e.target.value);
                saveAutoTheme({ night_scheme: e.target.value });
              }}
            />
          </Row>
          <Row title="纬度" desc="用于计算日出日落（如惠州 23.1）">
            <Input
              className="w-32 font-mono text-xs"
              value={lat}
              onChange={(e) => setLat(e.target.value)}
              onBlur={() => saveAutoTheme({ location_lat: lat })}
              onKeyDown={(e) => e.key === "Enter" && saveAutoTheme({ location_lat: lat })}
            />
          </Row>
          <Row title="经度" desc="用于计算日出日落（如惠州 114.4）">
            <Input
              className="w-32 font-mono text-xs"
              value={lng}
              onChange={(e) => setLng(e.target.value)}
              onBlur={() => saveAutoTheme({ location_lng: lng })}
              onKeyDown={(e) => e.key === "Enter" && saveAutoTheme({ location_lng: lng })}
            />
          </Row>
        </CardContent>
      </CollapsibleCard>

      <CollapsibleCard title={'候选窗'} desc={'候选词窗口的布局与外观'}>'''
assert d.count(old_card) == 1, 'card count=%d' % d.count(old_card)
d = d.replace(old_card, new_card, 1)

io.open(p, 'w', encoding='utf-8', errors='ignore').write(d)
print('AppearancePage.tsx patched')
