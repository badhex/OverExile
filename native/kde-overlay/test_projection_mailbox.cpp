#include "projection_mailbox.h"

#include <QCoreApplication>
#include <cstdlib>
#include <iostream>

using overexile::ProjectionMailbox;

namespace {
void require(bool condition, const char *message)
{
    if (!condition) {
        std::cerr << message << '\n';
        std::exit(1);
    }
}

QJsonObject frame(int x) { return QJsonObject{{"x", x}}; }
}

int main(int argc, char **argv)
{
    QCoreApplication app(argc, argv);
    ProjectionMailbox mailbox;
    require(mailbox.submit(1, frame(10), true), "first frame rejected");
    require(mailbox.submit(2, frame(20), true), "second frame rejected");
    require(mailbox.submit(3, frame(30), true), "third frame rejected");
    const auto newest = mailbox.take();
    require(newest && newest->generation == 3 && newest->projection["x"].toInt() == 30,
            "mailbox did not coalesce to the newest accepted frame");
    require(!mailbox.take(), "mailbox retained an obsolete frame");
    require(!mailbox.submit(2, frame(20), true), "older generation accepted");
    require(!mailbox.submit(3, frame(30), true), "duplicate generation accepted");

    require(mailbox.submit(4, frame(40), true), "next frame rejected");
    mailbox.clear(0); // Rust's unconditional reset uses generation zero.
    require(!mailbox.take(), "null clear retained a pending frame");
    require(!mailbox.submit(4, frame(40), true), "clear let duplicate generation resurrect");
    require(mailbox.submit(5, frame(50), true), "fresh frame rejected after clear");

    mailbox.clear(); // geometry/layout/visibility invalidation
    require(!mailbox.take(), "layout clear retained a pending frame");
    require(!mailbox.submit(5, frame(50), true), "layout clear let stale frame resurrect");

    require(mailbox.submit(6, frame(60), false), "hidden generation did not advance watermark");
    require(!mailbox.take(), "hidden frame was queued");
    require(!mailbox.submit(6, frame(60), true), "hidden frame replayed after readiness");
    require(mailbox.submit(7, frame(70), true), "fresh visible frame rejected");

    mailbox.clear(10);
    require(!mailbox.take(), "newer null generation retained pending frame");
    require(!mailbox.submit(9, frame(90), true), "older frame passed clear watermark");
    require(mailbox.submit(11, frame(110), true), "newer valid frame rejected");
    require(mailbox.hasPending() && mailbox.take()->generation == 11, "latest frame unavailable");
    std::cout << "Latest projection mailbox tests passed\n";
}
