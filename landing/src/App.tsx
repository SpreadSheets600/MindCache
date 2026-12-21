import { ArrowUpRight, Brain } from "lucide-react";
import StarBorder from "./components/rb/StarBorder";
import Magnet from "./components/rb/Magnet";
import SpotlightCard from "./components/rb/SpotlightCard";
import ScrollReveal from "./components/rb/ScrollReveal";
import CountUp from "./components/rb/CountUp";
import TextType from "./components/rb/TextType";
import SearchDemo from "./SearchDemo";

const REPO = "https://github.com/SpreadSheets600/MindCache";

const capture = [
  {
    t: "Automatic",
    d: "After you stay on a page for a while. 10 seconds by default.",
  },
  { t: "Keyboard", d: "Ctrl+Shift+S saves the current page." },
  { t: "Popup", d: 'A "Save to MindCache" button when auto-tracking is off.' },
  {
    t: "Right-click",
    d: "Save a page, a link or a text selection from the menu.",
  },
];

const flow = [
  ["Extract", "Clean text from the page, a transcript or repo metadata."],
  ["Embed", "A text embedding, plus keywords and entities."],
  ["Store", "SQLite for documents, FAISS for vectors, BM25 for words."],
  ["Search", "Your query runs against all three at once."],
  ["Rank", "Scores are fused and weak matches are dropped."],
];

const ranking = [
  ["Vector similarity", "FAISS cosine search over 768-dimension embeddings."],
  ["BM25", "Classic keyword matching for exact terms."],
  [
    "Metadata and recency",
    "Title and keyword overlap, platform details, and a decay for old pages.",
  ],
  [
    "Quality boosts",
    "Pages you spent over a minute on, long articles, GitHub, PDFs and docs, and pages you revisit rank higher.",
  ],
];

const H2 = ({ children }: { children: React.ReactNode }) => (
  <h2 className="mb-4 max-w-2xl text-4xl font-semibold leading-[1.08] tracking-tight md:text-5xl">
    {children}
  </h2>
);

export default function App() {
  return (
    <>
      <header className="mast">
        <nav className="mx-auto flex max-w-6xl items-center justify-between px-6 py-5 text-[15px]">
          <a className="brand" href="#">
            <Brain size={26} />
            MindCache
          </a>
          <div className="hidden gap-6 text-dim md:flex">
            <a href="#capture" className="hover:text-ink">
              Capture
            </a>
            <a href="#search" className="hover:text-ink">
              Search
            </a>
            <a href="#privacy" className="hover:text-ink">
              Privacy
            </a>
            <a href="#start" className="hover:text-ink">
              Start
            </a>
            <a href={REPO} className="hover:text-ink">
              GitHub
            </a>
          </div>
        </nav>
        <div className="spread">
          <div className="intro">
            <div className="edition">
              Local search for your personal archive
            </div>
            <h1>
              Find it by <em>memory.</em>
            </h1>
            <p>
              Describe the page, video or document you remember. MindCache
              searches your saved material by meaning, right on your computer.
            </p>
            <div className="actions">
              <a href={"#start"}>
                Set up locally <ArrowUpRight size={18} />
              </a>
              <a href="#sample">Try a search ↓</a>
            </div>
          </div>
          <div className="art" aria-hidden="true"></div>
        </div>
      </header>
      <div id="sample" className="mx-auto max-w-5xl px-6 pt-14">
        <SearchDemo />
      </div>

      <main className="mx-auto max-w-6xl px-6">
        <section id="capture" className="pt-24">
          <H2>You decide what gets saved.</H2>
          <p className="mb-10 max-w-xl text-dim">
            New installs start with automatic tracking off. Turn it on, or save
            pages one at a time.
          </p>
          <div className="grid gap-4 md:grid-cols-4">
            {capture.map((c) => (
              <SpotlightCard
                key={c.t}
                theme="light"
                className="rounded-2xl border border-line bg-card p-6"
                spotlightColor="rgba(47,111,87,0.2)"
              >
                <h3 className="mb-1 text-lg font-semibold">{c.t}</h3>
                <p className="text-[15.5px] text-dim">{c.d}</p>
              </SpotlightCard>
            ))}
          </div>
          <p className="mt-8 max-w-3xl text-dim">
            Login pages, binaries, images and documents are skipped, and you can
            exclude whole domains. Text is extracted in your browser with
            Defuddle, so it works behind logins and on pages built in
            JavaScript. YouTube transcripts and GitHub and X metadata are
            handled by their own extractors.
          </p>
        </section>

        <section className="pt-28">
          <H2>From a page to an answer.</H2>
          <p className="mb-10 max-w-xl text-dim">
            Everything captured is indexed on your computer.
          </p>
          <ol className="grid gap-3 md:grid-cols-5">
            {flow.map(([t, d], i) => (
              <li
                key={t}
                className="relative rounded-2xl border border-line bg-card p-5 text-[15px]"
              >
                <b className="mb-1 block">{t}</b>
                <span className="text-dim">{d}</span>
                {i < flow.length - 1 && (
                  <span
                    aria-hidden="true"
                    className="absolute -right-3.5 top-1/2 z-10 hidden -translate-y-1/2 font-bold text-clay md:block"
                  >
                    →
                  </span>
                )}
              </li>
            ))}
          </ol>
        </section>

        <section id="search" className="pt-28">
          <div className="grid items-start gap-12 md:grid-cols-2">
            <div>
              <H2>Words and meaning, together.</H2>
              <p className="mb-5 text-dim">
                Search matches the words you type right away, and the meaning
                follows a moment later. Notes, pages and uploaded files are
                searched together.
              </p>
              <p className="text-dim">
                Open the spotlight search from any tab with{" "}
                <kbd>Ctrl+Shift+K</kbd>. Results show a relevance percentage,
                the domain and keywords, and call out a Best Match (
                <CountUp to={65} suffix="% or more" duration={1.2} />) or a
                Strong Match (
                <CountUp to={55} suffix="% or more" duration={1.2} />
                ).
              </p>
            </div>
            <ul>
              {ranking.map(([t, d]) => (
                <li key={t} className="border-t border-line py-4">
                  <b className="block">{t}</b>
                  <span className="text-[15.5px] text-dim">{d}</span>
                </li>
              ))}
            </ul>
          </div>
        </section>

        <section className="pt-28">
          <H2>See how it connects.</H2>
          <ScrollReveal
            baseOpacity={0.15}
            blurStrength={4}
            textClassName="!text-3xl md:!text-4xl !leading-snug !font-medium"
          >
            A knowledge graph links documents with the people, companies,
            technologies and projects they mention, and with shared keywords.
            Filter by how often a keyword appears and choose how nodes are
            coloured.
          </ScrollReveal>
          <p className="mt-8 max-w-3xl text-dim">
            Ask for a summary of any saved item in the web app. Summaries use
            the generation model you choose, and sending anything to a remote
            service is opt-in.
          </p>
        </section>

        <section id="privacy" className="pt-28">
          <div className="rounded-3xl bg-soft p-8 md:p-12">
            <h2 className="mb-5 max-w-xl text-3xl font-semibold tracking-tight md:text-4xl">
              What stays on your computer, and what does not.
            </h2>
            <div className="grid gap-6 text-[#34423b] md:grid-cols-3">
              <p>
                Captured content and its indexes are stored locally. Embeddings
                always run on your computer with EmbeddingGemma 2, downloaded
                once from the Models page. Until it is downloaded, search falls
                back to words only.
              </p>
              <p>
                MindCache is not fully offline. Page fetching and model
                downloads use the network, and text generation can use Ollama or
                an OpenAI-compatible API with your own key. Remote endpoints
                need your explicit consent and HTTPS.
              </p>
              <p>
                You can pause tracking, keep search logging private, exclude
                domains, and clear what was stored.
              </p>
            </div>
          </div>
        </section>

        <section id="start" className="pt-28">
          <H2>Run it yourself.</H2>
          <p className="mb-8 max-w-xl text-dim">
            You need Python, uv, Node.js and npm. Then load{" "}
            <code>extension/dist/</code> as an unpacked extension in Chrome or
            Brave.
          </p>
          <div className="rounded-2xl bg-[#1c211e] p-6 font-mono text-[15px] leading-7 text-[#eef0ea]">
            <div className="text-[#8d968f]">
              # install the backend and build the extension
            </div>
            <div>./setup.sh</div>
            <div className="text-[#8d968f]"># start the local service</div>
            <div>./start.sh</div>
            <div className="text-[#8d968f]"># then open</div>
            <div>
              <TextType
                as="span"
                text={["http://127.0.0.1:8000/app/"]}
                typingSpeed={40}
                loop={false}
                cursorCharacter="▍"
                startOnVisible
              />
            </div>
          </div>
        </section>

        <section className="py-28">
          <div className="rounded-3xl bg-green px-8 py-20 text-center text-[#f1f6f2]">
            <h2 className="mx-auto mb-4 max-w-xl text-4xl font-semibold tracking-tight text-white md:text-5xl">
              Remember on purpose.
            </h2>
            <p className="mx-auto mb-8 max-w-md text-[#d3e4da]">
              Open source, with a web app, a browser extension and a Flutter
              desktop app sharing one memory.
            </p>
            <Magnet
              magnetStrength={0.3}
              padding={60}
              wrapperClassName="inline-block"
            >
              <StarBorder
                as="a"
                href={REPO}
                color="#ffffff"
                backgroundColor="#ffffff"
                textColor="#2f6f57"
                className="font-semibold"
              >
                Get MindCache
              </StarBorder>
            </Magnet>
          </div>
        </section>
      </main>

      <footer className="mx-auto flex max-w-6xl flex-wrap justify-between gap-3 px-6 pb-12 text-sm text-dim">
        <span>MindCache by SpreadSheets600</span>
        <a href={`${REPO}/tree/main/docs`} className="underline">
          Documentation
        </a>
      </footer>
    </>
  );
}
