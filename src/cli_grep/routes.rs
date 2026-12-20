//! The routes a search of one file can take, by name, which `--route` names.

pub(super) use trex::route_table::RouteSet;

/// A route a search of one file can take.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) enum Route {
    /// The file's sketch shows no line holds a match, and the file is not read.
    Unread,
    /// A search that does not stream, by the sketch's slots.
    SketchWhole,
    /// A streamed search, by the sketch's slots.
    SketchAhead,
    /// A token search that does not stream, by the sketch's slots for the
    /// literal texts its pattern requires, met with the slots of the file's
    /// token reading.
    SketchTextsWhole,
    /// A streamed token search, by those slots.
    SketchTextsAhead,
    /// A search under `-w` that does not stream, by the chunks the file's word
    /// reading keeps for its words, met with the sketch's slots for them.
    SketchWordsWhole,
    /// A streamed search under `-w`, by those places.
    SketchWordsAhead,
    /// The device's places, waited for.
    DeviceFirst,
    /// The cores stream the file with the device's places set ahead of them.
    DeviceAhead,
    /// The cores stream the file.
    Streamed,
    /// The file read whole.
    Whole,
    /// A raw search the split reads, by the places of the matches the split's
    /// walk of every token of the file finds: the tokens made on the first ask
    /// and kept in the file's lattice.
    Walk,
    /// A raw search of one word, or one of several, the split reads, by the
    /// places of the matches the split's column over the file's tokens finds:
    /// the tokens and the column made on the first ask and kept.
    Column,
}

/// What a sketch's route meets the places it reads with.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Meet {
    /// Nothing: the sketch's slots for a byte search, the token reading's
    /// chunks for a token search.
    Alone,
    /// A token search's literal texts, placed by the sketch, met with the
    /// chunks of its token reading.
    Texts,
    /// A `-w` search's words, by the chunks of the file's word reading, met
    /// with the sketch's slots for them.
    Words,
}

impl Route {
    /// What the route meets the sketch's places with, where it is a route of
    /// the sketch's.
    pub(super) fn meet(self) -> Meet {
        match self {
            Route::SketchTextsWhole | Route::SketchTextsAhead => Meet::Texts,
            Route::SketchWordsWhole | Route::SketchWordsAhead => Meet::Words,
            Route::Unread | Route::SketchWhole | Route::SketchAhead | Route::DeviceFirst | Route::DeviceAhead | Route::Streamed | Route::Whole | Route::Walk | Route::Column => Meet::Alone,
        }
    }

    /// Every route.
    pub(super) const ALL: [Route; 13] = [
        Route::Unread,
        Route::SketchWhole,
        Route::SketchAhead,
        Route::SketchTextsWhole,
        Route::SketchTextsAhead,
        Route::SketchWordsWhole,
        Route::SketchWordsAhead,
        Route::DeviceFirst,
        Route::DeviceAhead,
        Route::Streamed,
        Route::Whole,
        Route::Walk,
        Route::Column,
    ];
}

impl RouteSet for Route {
    const EVERY: &'static [Route] = &Route::ALL;

    fn name(self) -> &'static str {
        match self {
            Route::Unread => "unread",
            Route::SketchWhole => "sketch-whole",
            Route::SketchAhead => "sketch-ahead",
            Route::SketchTextsWhole => "sketch-texts-whole",
            Route::SketchTextsAhead => "sketch-texts-ahead",
            Route::SketchWordsWhole => "sketch-words-whole",
            Route::SketchWordsAhead => "sketch-words-ahead",
            Route::DeviceFirst => "device-first",
            Route::DeviceAhead => "device-ahead",
            Route::Streamed => "streamed",
            Route::Whole => "whole",
            Route::Walk => "walk",
            Route::Column => "column",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every search route is named by its own name, and a scan's route names
    /// none of a search's.
    #[test]
    fn every_search_route_reads_back_by_its_name() {
        for route in Route::ALL {
            assert_eq!(Route::named(route.name()), Some(route), "{route:?}");
        }
        assert_eq!(Route::named("lattice"), None, "a scan's route is no route of a search's");
    }
}
