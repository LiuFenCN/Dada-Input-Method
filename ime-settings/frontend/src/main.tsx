import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "./index.css";
import App from "./App";

// 窗口创建时 Rust 侧已按配置算好初始明暗，经 ?theme=dark 传入：
// 首帧绘制前先套好 .dark，避免深色模式下白屏闪一下。
if (new URLSearchParams(window.location.search).get("theme") === "dark") {
  document.documentElement.classList.add("dark");
}

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
