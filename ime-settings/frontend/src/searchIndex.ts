import type { NavKey } from "@/types";

/**
 * 设置页全局搜索索引：按「页面 / 卡片标题 / 同义关键词」命中。
 * title 是展示名；card 与 CollapsibleCard 的标题一致时，跳转后自动滚到并高亮卡片。
 */
export type SearchEntry = {
  page: NavKey;
  pageLabel: string;
  title: string;
  card?: string;
  keywords: string[];
};

export const SEARCH_INDEX: SearchEntry[] = [
  // 输入统计
  { page: "stats", pageLabel: "输入统计", title: "输入统计", keywords: ["统计", "字数", "速度", "打卡", "热力图"] },
  { page: "stats", pageLabel: "输入统计", title: "近 30 天", card: "近 30 天", keywords: ["统计", "趋势", "字数", "每天"] },
  { page: "stats", pageLabel: "输入统计", title: "今日时段分布", card: "今日时段分布", keywords: ["统计", "每小时", "时间"] },
  { page: "stats", pageLabel: "输入统计", title: "今日效率", card: "今日效率", keywords: ["统计", "按键", "选词", "命中率"] },
  { page: "stats", pageLabel: "输入统计", title: "高频词 Top 20", card: "高频词 Top 20", keywords: ["统计", "常用词", "高频"] },

  // 外观定制
  { page: "appearance", pageLabel: "外观定制", title: "主题模式", card: "主题模式", keywords: ["外观", "深色", "浅色", "暗黑", "夜间", "跟随系统"] },
  { page: "appearance", pageLabel: "外观定制", title: "候选窗背景样式", card: "候选窗背景样式", keywords: ["毛玻璃", "玻璃", "动态", "纯色", "流光", "星点", "背景"] },
  { page: "appearance", pageLabel: "外观定制", title: "输入方案", card: "输入方案", keywords: ["全拼", "双拼", "小鹤", "自然码", "智能ABC", "微软双拼", "搜狗双拼", "紫光双拼", "星空双拼", "首道双拼", "首道", "五笔", "五笔86", "方案", "输入方案分类", "其他方案"] },
  { page: "appearance", pageLabel: "外观定制", title: "日间/夜间配色", card: "日间/夜间配色", keywords: ["配色", "主题", "日出", "日落", "自动切换", "颜色"] },
  { page: "appearance", pageLabel: "外观定制", title: "候选窗", card: "候选窗", keywords: ["候选", "翻页", "每页", "每页候选数", "横排", "竖排", "字号", "字体", "圆角", "跟随光标"] },
  { page: "appearance", pageLabel: "外观定制", title: "候选字号", card: "候选字号", keywords: ["字号", "字体大小", "候选", "字体"] },
  { page: "appearance", pageLabel: "外观定制", title: "候选排列方向", card: "候选排列方向", keywords: ["横排", "竖排", "排列", "候选", "方向"] },
  { page: "appearance", pageLabel: "外观定制", title: "候选窗位置", card: "候选窗位置", keywords: ["位置", "跟随光标", "候选窗", "常驻"] },
  { page: "appearance", pageLabel: "外观定制", title: "上屏后联想", card: "上屏后联想", keywords: ["联想", "关联", "候选", "续写"] },
  { page: "appearance", pageLabel: "外观定制", title: "模糊拼音", card: "模糊拼音", keywords: ["模糊音", "zh=z", "ch=c", "sh=s", "拼音"] },
  { page: "appearance", pageLabel: "外观定制", title: "输出与翻译", card: "输出与翻译", keywords: ["繁体", "简体", "翻译", "中英空格", "语言"] },
  { page: "appearance", pageLabel: "外观定制", title: "繁体输出", card: "繁体输出", keywords: ["繁体", "简体", "转换"] },
  { page: "appearance", pageLabel: "外观定制", title: "快捷翻译", card: "快捷翻译", keywords: ["翻译", "三空格", "英文", "在线翻译"] },
  { page: "appearance", pageLabel: "外观定制", title: "中英之间自动补空格", card: "中英之间自动补空格", keywords: ["空格", "中英", "自动补空格", "排版"] },
  { page: "appearance", pageLabel: "外观定制", title: "候选窗自定义", card: "候选窗自定义", keywords: ["背景图", "角落装饰", "打字音效", "按键音", "音效", "外观"] },
  { page: "appearance", pageLabel: "外观定制", title: "敏感输入保护", card: "敏感输入保护", keywords: ["密码", "支付", "验证码", "PIN", "隐私", "安全", "敏感", "直通"] },
  { page: "appearance", pageLabel: "外观定制", title: "游戏模式", card: "游戏模式", keywords: ["游戏", "UE", "Unity", "Godot", "全局钩子", "DirectInput"] },

  // 常用语
  { page: "phrases", pageLabel: "常用语", title: "常用语", keywords: ["短语", "快捷短语", "触发词", "模板", "快捷回复"] },

  // 快捷键
  { page: "shortcuts", pageLabel: "快捷键", title: "快捷键设置", card: "快捷键设置", keywords: ["热键", "中英切换", "全半角", "标点", "翻页", "Ctrl", "Space"] },
  { page: "shortcuts", pageLabel: "快捷键", title: "输入行为", card: "输入行为", keywords: ["中英状态", "记住窗口", "切换窗口", "英文"] },

  // 按键提示
  { page: "keyviz", pageLabel: "按键提示", title: "按键提示", keywords: ["keyviz", "按键", "气泡", "按键可视化"] },
  { page: "keyviz", pageLabel: "按键提示", title: "开关", card: "开关", keywords: ["keyviz", "启用", "开机自启"] },
  { page: "keyviz", pageLabel: "按键提示", title: "位置", card: "位置", keywords: ["keyviz", "气泡位置", "屏幕"] },
  { page: "keyviz", pageLabel: "按键提示", title: "行为", card: "行为", keywords: ["keyviz", "停留", "显示时长", "隐藏"] },
  { page: "keyviz", pageLabel: "按键提示", title: "外观", card: "外观", keywords: ["keyviz", "字号", "颜色", "透明度"] },
  { page: "keyviz", pageLabel: "按键提示", title: "鼠标跟踪", card: "鼠标跟踪", keywords: ["keyviz", "鼠标", "点击", "滚轮"] },
  { page: "keyviz", pageLabel: "按键提示", title: "动画", card: "动画", keywords: ["keyviz", "淡入淡出", "动效"] },
  { page: "keyviz", pageLabel: "按键提示", title: "输入滤波", card: "输入滤波", keywords: ["keyviz", "过滤", "重要按键"] },

  // 剪贴板
  { page: "clipboard", pageLabel: "剪贴板", title: "剪贴板历史", keywords: ["剪贴板", "历史", "复制", "粘贴"] },
  { page: "clipboard", pageLabel: "剪贴板", title: "跨设备剪贴板同步", card: "跨设备剪贴板同步", keywords: ["同步", "剪贴板", "设备", "局域网", "手机"] },
  { page: "clipboard", pageLabel: "剪贴板", title: "文件接收目录", card: "文件接收目录", keywords: ["文件", "接收", "目录", "保存位置"] },

  // 设备配对
  { page: "pair", pageLabel: "设备配对", title: "本机与配对模式", card: "本机与配对模式", keywords: ["配对", "设备", "配对码", "局域网"] },
  { page: "pair", pageLabel: "设备配对", title: "配对请求", card: "配对请求", keywords: ["配对", "请求", "确认"] },
  { page: "pair", pageLabel: "设备配对", title: "发现设备", card: "发现设备", keywords: ["配对", "扫描", "附近设备", "搜索"] },
  { page: "pair", pageLabel: "设备配对", title: "已配对设备", card: "已配对设备", keywords: ["配对", "设备列表", "解绑", "删除设备"] },

  // 词库管理
  { page: "userdict", pageLabel: "词库管理", title: "词库管理", keywords: ["词库", "自学习", "用户词", "导入", "导出", "自定义词库", "词典", "删词", "合并重复词条", "去重", "长句", "重复"] },

  // 数字身份凭据
  { page: "vault", pageLabel: "数字身份凭据", title: "数字身份凭据", keywords: ["凭据", "凭证", "Vault", "DAA", "密码", "安全", "自动填充"] },
  { page: "vault", pageLabel: "数字身份凭据", title: "向数字身份申请凭据", card: "向数字身份申请凭据", keywords: ["凭据", "申请", "域名", "自动填充"] },
  { page: "vault", pageLabel: "数字身份凭据", title: "授权是怎么发生的", card: "授权是怎么发生的", keywords: ["凭据", "授权", "安全", "隐私"] },
  { page: "vault", pageLabel: "数字身份凭据", title: "为什么不在这里建保险箱", card: "为什么不在这里建保险箱", keywords: ["凭据", "保险箱", "密码库", "KDBX", "DAA"] },
];

function norm(s: string) {
  return s.toLowerCase().replace(/[\s_\-/]+/g, "");
}

export function searchSettings(query: string): SearchEntry[] {
  const q = norm(query);
  if (!q) return [];
  const scored: { entry: SearchEntry; score: number }[] = [];
  for (const entry of SEARCH_INDEX) {
    const title = norm(entry.title);
    const pageLabel = norm(entry.pageLabel);
    let score = 0;
    if (title === q) score = 120;
    else if (title.startsWith(q)) score = 100;
    else if (title.includes(q)) score = 80;
    if (pageLabel.includes(q)) score = Math.max(score, 70);
    for (const kw of entry.keywords) {
      const k = norm(kw);
      if (k === q) score = Math.max(score, 95);
      else if (k.startsWith(q)) score = Math.max(score, 85);
      else if (k.includes(q)) score = Math.max(score, 60);
    }
    if (score > 0) scored.push({ entry, score });
  }
  return scored
    .sort((a, b) => b.score - a.score)
    .slice(0, 8)
    .map((x) => x.entry);
}