# RustFS Erasure Codec website

直接打开 [docs/index.html](../index.html) 即可预览。部署时将 `docs/index.html` 和 `docs/assets/` 一起复制到发布目录，以发布目录作为静态站点根目录，无需构建。默认中文，英文链接使用 `?lang=en`，例如 `?lang=en#start`。分片交互仅模拟可恢复条件。

Open [docs/index.html](../index.html) directly. To deploy, copy `docs/index.html` and the `docs/assets/` folder into the site root. No build step is required. Chinese is the default. Use `?lang=en` for English, for example `?lang=en#start`. The playground simulates recoverability.

When updating the version, check the manifest, the two READMEs and the benchmark report linked in the performance section. Keep benchmark comparisons tied to their measured versions.
