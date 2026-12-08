#pragma once

#include <cstdint>

namespace overexile {

// Only a fresh, explicitly requested opening may receive compositor focus.
class FocusPreparation {
public:
    enum class Status { Waiting, Ready, Denied };

    bool request()
    {
        if (requested_) return false;
        requested_ = true;
        status_ = Status::Waiting;
        ++epoch_;
        return true;
    }

    void cancel()
    {
        requested_ = false;
        status_ = Status::Waiting;
    }

    bool accepts(std::uint64_t epoch) const
    {
        return requested_ && epoch == epoch_ && status_ != Status::Denied;
    }

    bool acknowledge(std::uint64_t epoch, Status status)
    {
        if (!accepts(epoch) || status == status_) return false;
        status_ = status;
        return true;
    }

    std::uint64_t epoch() const { return epoch_; }
    bool requested() const { return requested_; }
    bool ready(bool requiresPreparation = true) const
    {
        return requested_ && status_ != Status::Denied
            && (!requiresPreparation || status_ == Status::Ready);
    }
    bool denied() const { return requested_ && status_ == Status::Denied; }

private:
    std::uint64_t epoch_ = 0;
    Status status_ = Status::Waiting;
    bool requested_ = false;
};

} // namespace overexile
