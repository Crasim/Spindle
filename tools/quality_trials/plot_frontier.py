"""Render the pre-specified difficulty tiers from the published final answers."""

from pathlib import Path

from frontier_report import metrics, substantive_success
from summarize import records


def main():
    import matplotlib.pyplot as plt

    plt.rcParams["svg.hashsalt"] = "spindle-workflow-study"
    plt.rcParams["svg.fonttype"] = "none"
    root = Path(__file__).resolve().parents[2]
    data = Path(__file__).with_name("results") / "frontier-2026-12-04.jsonl.gz"
    scores, _ = metrics(records(data), substantive_success)
    models = sorted({model for model, _, _, _ in scores})
    fig, axes = plt.subplots(
        1, len(models), figsize=(4.7 * len(models), 3.9), sharey=True, squeeze=False
    )
    styles = [
        ("direct", "Direct", "#315fa1", "o", "-"),
        ("combined", "Skill + expansion", "#a3460d", "s", "--"),
        ("planned-team", "Plan + team", "#167960", "^", ":"),
    ]
    for ax, model in zip(axes[0], models):
        for j, (arm, label, color, marker, style) in enumerate(styles):
            points = [scores[model, 211, i, arm] for i in (1, 2, 3)]
            if any(p["total"] != 4 for p in points):
                raise ValueError("Incomplete comparison")
            ax.plot(
                [i + 0.048 * (j - 1) for i in (1, 2, 3)],
                [p["pass"] for p in points],
                color=color,
                marker=marker,
                ls=style,
                linewidth=2,
                label=label,
            )
        ax.set(
            title=model,
            xticks=[1, 2, 3],
            xticklabels=["Anchor", "Intermediate", "Hard"],
            ylim=(-0.2, 4.2),
            yticks=range(5),
        )
        ax.spines[["top", "right"]].set_visible(False)
        ax.grid(axis="y", alpha=0.22)
    axes[0, 0].set_ylabel("Tasks passed out of four")
    fig.suptitle("What changed as the tasks got harder?", fontweight="bold")
    handles, labels = axes[0, 0].get_legend_handles_labels()
    fig.legend(
        handles,
        labels,
        loc="lower center",
        ncol=3,
        frameon=False,
        bbox_to_anchor=(0.5, 0.07),
    )
    fig.text(
        0.5,
        0.035,
        "One task per domain and tier. Evaluation seed 211. Creative scores include a blinded reading.",
        ha="center",
        fontsize=9,
    )
    fig.tight_layout(rect=(0, 0.2, 1, 0.94))
    output = root / "docs/quality-frontier.svg"
    fig.savefig(output, metadata={"Date": None}, bbox_inches="tight")
    plt.close(fig)
    lines = output.read_text(encoding="utf8").splitlines()
    output.write_text(
        "\n".join(line.rstrip() for line in lines) + "\n", encoding="utf8"
    )


if __name__ == "__main__":
    main()
