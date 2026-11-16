import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "./index.css";
import App from "./App";
import { applyThemeTokens } from "./lib/themeTokens";

// 【v293】先套主题 token 再渲染：避免"白板 → 玻璃"的闪一下
applyThemeTokens();

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
