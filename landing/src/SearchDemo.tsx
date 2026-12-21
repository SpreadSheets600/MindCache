import { useState } from "react";
import { AnimatePresence, motion } from "motion/react";

// Made-up pages and scores, to show how results read. This is not the real search.
const DATA = [
  { q: "that article about keeping a database fast", r: [["Why your Postgres queries are slow", "use-the-index.example · read 4 min", "92%", "Best match · meaning"], ["SQLite performance tuning", "sqlite.example/optimize", "71%", "Strong match · meaning"], ["Notes: indexing strategy", "your note", "58%", "Strong match · keywords"]] },
  { q: "the video on how transformers work", r: [["Attention is all you need, explained", "video.example · transcript", "94%", "Best match · transcript"], ["Illustrated guide to attention", "blog.example/attention", "73%", "Best match · meaning"], ["Paper: Attention Is All You Need", "uploaded PDF", "61%", "Strong match · keywords"]] },
  { q: "repo for tidying browser tabs", r: [["TidyTabs", "github.example · repository", "90%", "Best match · title"], ["Tab Suspender, a Chrome extension", "store.example", "66%", "Best match · meaning"], ["Group tabs with the tabGroups API", "docs.example", "56%", "Strong match · keywords"]] },
];

export default function SearchDemo() {
  const [i, setI] = useState(0);
  return (
    <div className="rounded-3xl border border-line bg-card/90 p-5 shadow-[0_40px_80px_-50px_rgba(28,33,30,0.5)] backdrop-blur md:p-7">
      <div className="flex min-h-14 items-center gap-3 rounded-xl border-[1.5px] border-ink bg-white px-4 text-lg">
        <span className="text-dim">Search</span>
        <AnimatePresence mode="wait">
          <motion.strong key={i} initial={{ opacity: 0, y: 6 }} animate={{ opacity: 1, y: 0 }} exit={{ opacity: 0 }} transition={{ duration: 0.18 }} className="font-semibold">{DATA[i].q}</motion.strong>
        </AnimatePresence>
      </div>
      <div role="group" aria-label="Sample searches" className="my-4 flex flex-wrap gap-2.5">
        {DATA.map((d, j) => (
          <button key={d.q} aria-pressed={i === j} onClick={() => setI(j)}
            className={`rounded-full border px-4 py-2 text-[15px] transition-colors ${i === j ? "border-green bg-green text-white" : "border-line bg-bg hover:border-ink"}`}>{d.q}</button>
        ))}
      </div>
      <ul className="grid gap-2.5" aria-live="polite">
        <AnimatePresence mode="popLayout">
          {DATA[i].r.map(([t, s, p, m], k) => (
            <motion.li key={i + t} initial={{ opacity: 0, y: 10 }} animate={{ opacity: 1, y: 0 }} exit={{ opacity: 0 }} transition={{ delay: k * 0.07, duration: 0.25 }}
              className="grid grid-cols-[1fr_auto] gap-x-5 rounded-xl border border-line bg-white px-4 py-3.5">
              <b className="font-semibold">{t}</b>
              <span className="row-span-2 text-right font-bold text-green">{p}<i className="block text-xs font-medium not-italic text-dim">{m}</i></span>
              <small className="text-dim">{s}</small>
            </motion.li>
          ))}
        </AnimatePresence>
      </ul>
      <p className="mt-4 text-[13.5px] text-dim">A sample of how results read, with made-up pages and scores. It is not running the real search.</p>
    </div>
  );
}
