import PrismTVCore
import SwiftUI

struct PlayTarget: Identifiable {
    let id: String
    let title: String
    let startMs: Int64
}

struct ItemDetailScreen: View {
    let item: TVMediaItemSummary
    @ObservedObject var store: PrismTVStore

    @State private var detail: TVMediaItemDetail?
    @State private var seasons: [TVMediaItemSummary] = []
    @State private var selectedSeasonId: String?
    @State private var episodes: [TVMediaItemSummary] = []
    @State private var activePlay: PlayTarget?

    private var isSeries: Bool { item.itemKind == "series" }

    private var resumePositionMs: Int64 {
        guard let p = (detail?.summary ?? item).progress, !p.completed, p.positionMs > 0 else { return 0 }
        return p.positionMs
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 36) {
                VStack(alignment: .leading, spacing: 18) {
                    HStack(spacing: 16) {
                        if let year = item.year { Text(String(year)) }
                        if let rating = detail?.contentRating {
                            Text(rating)
                                .padding(.horizontal, 10)
                                .padding(.vertical, 4)
                                .background(Color.white.opacity(0.12))
                                .clipShape(RoundedRectangle(cornerRadius: 8))
                        }
                        if let dur = item.durationMs, dur > 60_000 {
                            Text("\(dur / 60_000) min")
                        }
                        if let genres = detail?.genres, !genres.isEmpty {
                            Text(genres.prefix(3).joined(separator: " · "))
                        }
                    }
                    .font(.callout)
                    .foregroundStyle(.secondary)

                    Text(item.title)
                        .font(.system(size: 56, weight: .bold))

                    if let overview = item.overview, !overview.isEmpty {
                        Text(overview)
                            .font(.body)
                            .foregroundStyle(.secondary)
                            .frame(maxWidth: 1100, alignment: .leading)
                    }

                    HStack(spacing: 24) {
                        if !isSeries {
                            Button(resumePositionMs > 0 ? "Resume" : "Play") {
                                activePlay = PlayTarget(id: item.id, title: item.title, startMs: resumePositionMs)
                            }
                            if resumePositionMs > 0 {
                                Button("Start Over") {
                                    activePlay = PlayTarget(id: item.id, title: item.title, startMs: 0)
                                }
                            }
                        } else if let firstEp = episodes.first(where: { !($0.progress?.completed ?? false) }) ?? episodes.first {
                            Button("Play Episode") {
                                let start = (firstEp.progress?.completed == false) ? (firstEp.progress?.positionMs ?? 0) : 0
                                activePlay = PlayTarget(id: firstEp.id, title: firstEp.title, startMs: start)
                            }
                        }
                    }
                    .padding(.top, 8)
                }

                if isSeries && !seasons.isEmpty {
                    if seasons.count > 1 {
                        ScrollView(.horizontal) {
                            HStack(spacing: 20) {
                                ForEach(seasons) { season in
                                    Button(season.title) {
                                        selectedSeasonId = season.id
                                    }
                                }
                            }
                        }
                    }
                    VStack(alignment: .leading, spacing: 16) {
                        Text("Episodes")
                            .font(.title3.bold())
                        ForEach(episodes) { ep in
                            Button {
                                let start = (ep.progress?.completed == false) ? (ep.progress?.positionMs ?? 0) : 0
                                activePlay = PlayTarget(id: ep.id, title: ep.title, startMs: start)
                            } label: {
                                HStack {
                                    VStack(alignment: .leading, spacing: 6) {
                                        Text("S\(ep.seasonNumber ?? 1)E\(ep.episodeNumber ?? 1) · \(ep.title)")
                                            .font(.headline)
                                        if let overview = ep.overview, !overview.isEmpty {
                                            Text(overview)
                                                .font(.caption)
                                                .foregroundStyle(.secondary)
                                                .lineLimit(2)
                                        }
                                    }
                                    Spacer()
                                    if let dur = ep.durationMs, dur > 0 {
                                        Text("\(max(1, dur / 60_000))m")
                                            .font(.callout)
                                            .foregroundStyle(.secondary)
                                    }
                                }
                                .padding(.vertical, 12)
                            }
                        }
                    }
                }
            }
            .padding(70)
        }
        .task {
            detail = try? await store.client.itemDetail(id: item.id)
            if isSeries {
                let loadedSeasons = (try? await store.client.itemChildren(id: item.id)) ?? []
                seasons = loadedSeasons
                selectedSeasonId = loadedSeasons.first?.id
            }
        }
        .task(id: selectedSeasonId) {
            guard let sid = selectedSeasonId else { return }
            episodes = (try? await store.client.itemChildren(id: sid)) ?? []
        }
        .fullScreenCover(item: $activePlay) { play in
            PlayerScreen(target: play, store: store) {
                if let season = selectedSeasonId {
                    if let updated = try? await store.client.itemChildren(id: season), selectedSeasonId == season {
                        episodes = updated
                    }
                } else if let updated = try? await store.client.itemDetail(id: item.id) {
                    detail = updated
                }
                await store.reloadHome()
            }
        }
    }
}

struct CollectionDetailScreen: View {
    let collection: TVCollectionSummary
    @ObservedObject var store: PrismTVStore
    @State private var items: [TVMediaItemSummary] = []

    var body: some View {
        CatalogGridScreen(title: collection.name, items: items, store: store)
            .task {
                if let detail = try? await store.client.collectionDetail(id: collection.id) {
                    items = detail.items
                }
            }
    }
}
