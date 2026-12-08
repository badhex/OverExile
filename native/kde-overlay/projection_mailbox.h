#pragma once

#include <QJsonObject>
#include <QtGlobal>
#include <algorithm>
#include <optional>
#include <utility>

namespace overexile {

// One replaceable presentation slot. All operations run on the helper's
// GUI thread. The high-water mark survives clears, so duplicates/older
// frames cannot resurrect after a mode, geometry, or visibility change.
class ProjectionMailbox final {
public:
    struct Frame {
        quint64 generation;
        QJsonObject projection;
    };

    bool submit(quint64 generation, QJsonObject projection, bool eligible)
    {
        if (generation <= latest_)
            return false;
        latest_ = generation;
        if (eligible)
            pending_ = Frame{generation, std::move(projection)};
        else
            pending_.reset();
        return true;
    }

    void clear(std::optional<quint64> generation = {})
    {
        if (generation)
            latest_ = std::max(latest_, *generation);
        pending_.reset();
    }

    bool hasPending() const { return pending_.has_value(); }

    std::optional<Frame> take()
    {
        return std::exchange(pending_, std::nullopt);
    }

private:
    quint64 latest_ = 0;
    std::optional<Frame> pending_;
};

} // namespace overexile
