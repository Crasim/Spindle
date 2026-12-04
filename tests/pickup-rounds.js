(() => {
    const start = document.querySelector("#start");
    const board = document.querySelector("#board");
    const score = document.querySelector("#score");
    const right = () => document.dispatchEvent(new KeyboardEvent("keydown", {key: "ArrowRight", bubbles: true}));
    function expect(actual, expected, step) {
        if (actual !== expected) throw new Error(step + ": expected " + expected + ", saw " + actual);
    }
    for (let round = 1; round <= 2; round++) {
        start.click();
        expect(board.textContent, "P*...", "starting board");
        expect(score.textContent, "0", "starting score in round " + round);
        right();
        expect(board.textContent, ".P...", "collect star");
        expect(score.textContent, "1", "score after pickup");
        right();
        expect(board.textContent, "..P..", "move after pickup");
        expect(score.textContent, "1", "empty tile must not score");
    }
    return true;
})()
