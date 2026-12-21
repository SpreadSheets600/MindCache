import screenImage from "./screen.webp";
import { createRoot } from "react-dom/client";
import { useState } from "react";
import { Orbit as Logo, ArrowUpRight } from "lucide-react";
import "@fontsource-variable/geist";
import "./site.css";
const repo = "https://github.com/SpreadSheets600/MindCache";
const download = "https://github.com/SpreadSheets600/MindCache#quick-start";
function Action() {
  return (
    <a className="action" href={download}>
      Read setup guide
      <ArrowUpRight size={18} />
    </a>
  );
}
function Site() {
  const samples = [
    [
      "That essay about getting in the zone",
      "Finding flow at work",
      "Long stretches of uninterrupted attention help us settle into difficult tasks.",
    ],
    [
      "Why was my database lagging?",
      "An introduction to query plans",
      "A sequential scan visits every row. A suitable index can reduce the work.",
    ],
    [
      "The talk about how birds travel",
      "Navigation in migratory species",
      "Some species use Earth’s magnetic field to orient themselves.",
    ],
  ];
  const [index, set] = useState(0);
  const [query, title, excerpt] = samples[index];
  return (
    <>
      <header>
        <strong>
          <Logo aria-hidden="true" size={29} />
          MindCache
        </strong>
        <a href={repo}>
          GitHub <ArrowUpRight size={16} />
        </a>
      </header>
      <main>
        <section className="split">
          <div className="copy">
            <h1>
              Remember the idea<span>.</span>
              <br />
              Find the page<span>.</span>
            </h1>
            <p>
              MindCache searches pages you choose to save, even when the words
              you remember are different.
            </p>
            <Action />
          </div>
          <svg className="orbit" viewBox="-250 -250 500 500" aria-hidden="true">
            {Array.from({ length: 130 }, (_, i) => (
              <ellipse
                key={i}
                rx={200 + 20 * Math.sin(i * 0.15)}
                ry={70 + 42 * Math.cos(i * 0.09)}
                transform={`rotate(${i * 1.4}) translate(24 0)`}
              />
            ))}
          </svg>
        </section>
        <section className="search">
          <h2>Try a memory</h2>
          <p>Choose a sample query to see the matching passage.</p>
          <div className="choices">
            {["Deep work", "Databases", "Migration"].map((q, i) => (
              <button key={q} onClick={() => set(i)} aria-pressed={i === index}>
                {q}
              </button>
            ))}
          </div>
          <article aria-live="polite">
            <strong>“{query}”</strong>
            <h3>{title}</h3>
            <p>{excerpt}</p>
          </article>
        </section>
        <section className="capture">
          <h2>Your workspace</h2>
          <figure>
            <div>
              <a target="_blank" rel="noopener" href={screenImage}>
                <img
                  loading="lazy"
                  src={screenImage}
                  alt="MindCache Documents workspace with search, note capture and recent pages"
                />
              </a>
            </div>
            <figcaption>
              The Documents view with sample pages and notes. Open the image for
              full size.
            </figcaption>
          </figure>
        </section>
        <section className="split">
          <h2>What stays local?</h2>
          <p>
            Your computer builds the search index with EmbeddingGemma 2. Search
            works without a text generator. If you enable generation, you can
            choose a local model or a remote provider.
          </p>
        </section>
        <section className="split">
          <h2>Capture your first page</h2>
          <div className="copy">
            <p>
              Install the local service, load the extension in Chrome or Brave
              and download the embedding model. Choose a page in your browser to
              start your collection.
            </p>
            <Action />
          </div>
        </section>
      </main>
      <footer>
        <a href={repo}>MindCache on GitHub</a>
        <Action />
      </footer>
    </>
  );
}
createRoot(document.getElementById("root")!).render(<Site />);
