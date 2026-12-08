#include "focus_preparation.h"
#include <cstdlib>
#include <iostream>

static void require(bool result, const char *message)
{
    if (!result) { std::cerr << message << '\n'; std::exit(1); }
}

int main()
{
    using overexile::FocusPreparation;
    using Status = FocusPreparation::Status;
    FocusPreparation focus;
    require(!focus.requested(), "idle overlay must not request focus");
    require(focus.request(), "explicit request opens an epoch");
    const auto first = focus.epoch();
    require(!focus.ready(), "do not grant keyboard input before compositor acknowledgement");
    require(focus.acknowledge(first, Status::Ready), "accept acknowledgement of this request");
    require(focus.ready(), "prepared request may acquire keyboard input");
    require(!focus.request() && focus.epoch() == first, "repeated interaction retains its prepared lease");
    focus.cancel();
    require(!focus.ready(), "hide, collapse and replacement revoke preparation");
    require(!focus.acknowledge(first, Status::Ready), "closed lease cannot be reopened by late acknowledgement");
    require(focus.request(), "a new user opening requires a fresh acknowledgement");
    const auto second = focus.epoch();
    require(second != first && !focus.ready(), "new opening is not pre-authorized");
    require(!focus.acknowledge(first, Status::Ready), "old acknowledgement cannot authorize new focus");
    require(focus.acknowledge(second, Status::Denied) && !focus.ready(), "foreign focus revokes permission");
    require(!focus.acknowledge(second, Status::Ready), "a denied opening may not regain permission without new intent");
    require(!focus.ready(false), "capability failure must not activate an already denied opening");
    focus.cancel();
    require(focus.request() && focus.ready(false), "an explicitly renewed opening may use fallback keyboard access");
    require(!focus.ready(), "a supported compositor still requires a fresh acknowledgement");
    require(focus.acknowledge(focus.epoch(), Status::Ready) && focus.ready(), "fresh user request can be prepared");
    require(focus.acknowledge(focus.epoch(), Status::Denied) && !focus.ready(), "losing compositor ownership revokes active grant");
    std::cout << "Native focus acknowledgement epochs passed\n";
}
