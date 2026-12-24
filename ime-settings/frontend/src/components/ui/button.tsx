import * as React from "react";
import { cn } from "@/lib/utils";

type Variant = "default" | "secondary" | "outline" | "ghost" | "destructive";
type Size = "default" | "sm" | "lg" | "icon";

// 【v388 Apple 风】实色系统控件，去掉玻璃按钮的厚重高光；轮廓按钮保持轻量描边。
const variants: Record<Variant, string> = {
  default:
    "bg-primary text-primary-foreground shadow-[0_1px_2px_rgba(0,0,0,.08)] hover:bg-primary/90",
  secondary: "bg-secondary text-secondary-foreground hover:bg-secondary/80",
  outline:
    "border border-border bg-card/60 text-foreground hover:bg-foreground/[0.05] dark:bg-white/[0.06] dark:hover:bg-white/[0.1]",
  ghost: "text-foreground hover:bg-foreground/[0.06] dark:hover:bg-white/[0.08]",
  destructive:
    "bg-destructive text-destructive-foreground shadow-[0_1px_2px_rgba(0,0,0,.08)] hover:bg-destructive/90",
};

const sizes: Record<Size, string> = {
  default: "h-8 px-3.5 text-[13px]",
  sm: "h-7 px-2.5 text-xs",
  lg: "h-9 px-5 text-[13px]",
  icon: "h-8 w-8",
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
          "btn-glass inline-flex items-center justify-center gap-1.5 whitespace-nowrap rounded-[9px] font-medium",
          "focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring/60 focus-visible:ring-offset-2 focus-visible:ring-offset-background",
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