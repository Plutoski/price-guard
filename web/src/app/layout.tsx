import type { Metadata } from "next";
import "@fontsource/chivo-mono/400.css";
import "@fontsource/chivo-mono/500.css";
import "@fontsource/chivo-mono/800.css";
import "./page.css";

export const metadata: Metadata = {
  metadataBase: new URL("https://price-guard-theta.vercel.app"),
  twitter: { card: "summary_large_image" },
  title: "Price Guard: stop a Blend pool lending on a bad price",
  description:
    "A circuit breaker for Blend pools that already exist on Stellar. Anyone can pause borrowing when independent oracles disagree with the pool's price.",
};

export default function RootLayout({ children }: { children: React.ReactNode }) {
  return (
    <html lang="en">
      <body>{children}</body>
    </html>
  );
}
