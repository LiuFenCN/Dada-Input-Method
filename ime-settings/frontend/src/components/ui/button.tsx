import * as React from "react";
import { cn } from "@/lib/utils";

type Variant = "default" | "secondary" | "outline" | "ghost" | "destructive";
type Size = "default" | "sm" | "lg" | "icon";

// 液态玻璃按钮：半透明主色 + backdrop-filter 微模糊（强度由 .btn-glass 提供）。
// 用 85%/95% 而非纯色，是为了让背后的光斑能透出一点点 —— 这是玻璃感的关键；
// 但保持足够不透明，避免「字压在彩色光斑上看不清」。
const variants: Record<Variant, string> = {
  default: "bg-primary/85 text-primary-foreground hover:bg-primary/95",
  secondary: "bg-secondary/70 text-secondary-foreground hover:bg-secondary/90",
  outline:
    "border border-border bg-foreground/5 hover:bg-foreground/10 hover:text-accent-foreground",
  ghost: "hover:bg-foreground/10 hover:text-accent-foreground",
  destructive: "bg-destructive/88 text-destructive-foreground hover:bg-destructive/95",
};

const sizes: Record<Size, string> = {
  default: "h-9 px-4 py-2",
  sm: "h-8 rounded-lg px-3 text-xs",
  lg: "h-10 rounded-xl px-8",
  icon: "h-9 w-9",
};

export interface ButtonProps
  extends React.ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: Variant;
  size?: Size;
}

const Button = React.forwardRef<HTMLButtonElement, ButtonProps>(
  ({ className, variant = "default", size = "default", ...props }, ref) => {
    return (
      <button
        className={cn(
          "btn-glass inline-flex items-center justify-center gap-2 whitespace-nowrap rounded-lg text-sm font-medium",
          "focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 focus-visible:ring-offset-background",
          "disabled:pointer-events-none disabled:opacity-50",
          variants[variant],
          sizes[size],
          className,
        )}
        ref={ref}
        {...props}
      />
    );
  },
);
Button.displayName = "Button";

export { Button };
