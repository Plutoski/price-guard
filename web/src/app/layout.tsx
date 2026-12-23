import type { Metadata } from "next";
import "@fontsource/chivo-mono/400.css";
import "@fontsource/chivo-mono/500.css";
import "@fontsource/chivo-mono/800.css";
import "./page.css";

export const metadata: Metadata = {
  metadataBase: new URL("https://price-guard-theta.vercel.app"),
  twitter: { card: "summary_large_image" },
  title: "Price Guard: one price, three oracles, no blind trust",
  description:
    "A Soroban contract that takes the median of Reflector, RedStone and Chainlink on Stellar and refuses stale or manipulated prices.",
};

export default function RootLayout({ children }: { children: React.ReactNode }) {
  return (
    <html lang="en">
      <body>{children}</body>
    </html>
  );
}
