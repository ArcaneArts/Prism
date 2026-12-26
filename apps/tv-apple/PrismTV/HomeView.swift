import PrismTVCore
import SwiftUI

struct MainTabView: View {
    @ObservedObject var store: PrismTVStore

    var body: some View {
        TabView {
            NavigationStack {
                HomeShelfScreen(store: store)
            }
            .tabItem { Label("Home", systemImage: "house.fill") }

            NavigationStack {
                CatalogListScreen(title: "Movies", list: store.movies, store: store)
            }
            .tabItem { Label("Movies", systemImage: "film.fill") }

            NavigationStack {
                CatalogListScreen(title: "Shows", list: store.shows, store: store)
            }
            .tabItem { Label("Shows", systemImage: "tv.fill") }

            NavigationStack {
                CollectionsScreen(store: store)
            }
            .tabItem { Label("Collections", systemImage: "square.stack.3d.up.fill") }

            AccountScreen(store: store)
                .tabItem { Label("Account", systemImage: "person.crop.circle") }
        }
        .task {
            await store.reloadHome()
        }
    }
}

struct HomeShelfScreen: View {
    @ObservedObject var store: PrismTVStore

    private var continueItems: [TVMediaItemSummary] {
        guard let home = store.home else { return [] }
        var seen = Set<String>()
        return (home.continueWatching + home.upNext).filter { seen.insert($0.id).inserted }
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 48) {
                if !continueItems.isEmpty {
                    ShelfRow(title: "Continue Watching", items: continueItems, store: store)
                }
                if let movies = store.home?.recentMovies, !movies.isEmpty {
                    ShelfRow(title: "Movies", items: movies, store: store)
                }
                if let shows = store.home?.recentSeries, !shows.isEmpty {
                    ShelfRow(title: "Shows", items: shows, store: store)
                }
                if !store.collections.isEmpty {
                    CollectionShelfRow(collections: store.collections, store: store)
                }
                if store.home == nil {
                    ProgressView("Loading library…")
                        .frame(maxWidth: .infinity, minHeight: 300)
                }
            }
            .padding(.horizontal, 60)
            .padding(.vertical, 40)
        }
    }
}

struct ShelfRow: View {
    let title: String
    let items: [TVMediaItemSummary]
    @ObservedObject var store: PrismTVStore

    var body: some View {
        VStack(alignment: .leading, spacing: 20) {
            Text(title)
                .font(.title3.bold())
            ScrollView(.horizontal) {
                LazyHStack(spacing: 36) {
                    ForEach(items) { item in
                        NavigationLink {
                            ItemDetailScreen(item: item, store: store)
                        } label: {
                            PosterTile(item: item, posterURL: store.client.artifactURL(id: item.posterArtifactId))
                        }
                        .buttonStyle(.card)
                    }
                }
                .padding(.vertical, 16)
            }
        }
    }
}

struct PosterTile: View {
    let item: TVMediaItemSummary
    let posterURL: URL?

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            ZStack(alignment: .bottomLeading) {
                if let posterURL {
                    AsyncImage(url: posterURL) { phase in
                        switch phase {
                        case .success(let image):
                            image.resizable().scaledToFill()
                        default:
                            placeholder
                        }
                    }
                } else {
                    placeholder
                }

                if let prog = item.progress, !prog.completed, prog.percentComplete > 0 {
                    GeometryReader { geo in
                        VStack {
                            Spacer()
                            ZStack(alignment: .leading) {
                                Rectangle().fill(Color.white.opacity(0.25)).frame(height: 6)
                                Rectangle()
                                    .fill(Color.red)
                                    .frame(width: geo.size.width * prog.percentComplete, height: 6)
                            }
                        }
                    }
                }
            }
            .frame(width: 250, height: 375)
            .clipShape(RoundedRectangle(cornerRadius: 16))

            Text(item.title)
                .font(.callout.weight(.semibold))
                .lineLimit(1)
                .frame(width: 250, alignment: .leading)
            if let year = item.year {
                Text(String(year))
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
        }
    }

    private var placeholder: some View {
        LinearGradient(
            colors: [Color(red: 0.18, green: 0.12, blue: 0.34), Color(red: 0.06, green: 0.06, blue: 0.09)],
            startPoint: .topLeading,
            endPoint: .bottomTrailing
        )
        .overlay {
            Image(systemName: item.itemKind == "series" ? "tv" : "film")
                .font(.largeTitle)
                .foregroundStyle(.white.opacity(0.6))
        }
    }
}

/// Every movie or show, loaded a page at a time as the grid scrolls.
struct CatalogListScreen: View {
    let title: String
    @ObservedObject var list: TVCatalogList
    @ObservedObject var store: PrismTVStore

    var body: some View {
        CatalogGridScreen(title: title, items: list.items, store: store) { item in
            Task { await list.load(near: item) }
        }
        .task { await list.load() }
    }
}

struct CatalogGridScreen: View {
    let title: String
    let items: [TVMediaItemSummary]
    @ObservedObject var store: PrismTVStore
    var onShow: (TVMediaItemSummary) -> Void = { _ in }

    private let columns = [GridItem(.adaptive(minimum: 250), spacing: 40)]

    var body: some View {
        ScrollView {
            LazyVGrid(columns: columns, spacing: 48) {
                ForEach(items) { item in
                    NavigationLink {
                        ItemDetailScreen(item: item, store: store)
                    } label: {
                        PosterTile(item: item, posterURL: store.client.artifactURL(id: item.posterArtifactId))
                    }
                    .buttonStyle(.card)
                    .onAppear { onShow(item) }
                }
            }
            .padding(60)
        }
        .navigationTitle(title)
    }
}

struct CollectionShelfRow: View {
    let collections: [TVCollectionSummary]
    @ObservedObject var store: PrismTVStore

    var body: some View {
        VStack(alignment: .leading, spacing: 20) {
            Text("Collections")
                .font(.title3.bold())
            ScrollView(.horizontal) {
                LazyHStack(spacing: 36) {
                    ForEach(collections) { col in
                        NavigationLink {
                            CollectionDetailScreen(collection: col, store: store)
                        } label: {
                            VStack(alignment: .leading, spacing: 8) {
                                Text(col.name)
                                    .font(.headline)
                                    .lineLimit(2)
                                Text("\(col.itemCount) titles")
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                            }
                            .padding(28)
                            .frame(width: 340, height: 190, alignment: .bottomLeading)
                            .background(Color.white.opacity(0.08))
                            .clipShape(RoundedRectangle(cornerRadius: 20))
                        }
                        .buttonStyle(.card)
                    }
                }
                .padding(.vertical, 16)
            }
        }
    }
}

struct CollectionsScreen: View {
    @ObservedObject var store: PrismTVStore
    private let columns = [GridItem(.adaptive(minimum: 340), spacing: 40)]

    var body: some View {
        ScrollView {
            LazyVGrid(columns: columns, spacing: 40) {
                ForEach(store.collections) { col in
                    NavigationLink {
                        CollectionDetailScreen(collection: col, store: store)
                    } label: {
                        VStack(alignment: .leading, spacing: 8) {
                            Text(col.name)
                                .font(.headline)
                            Text("\(col.itemCount) titles")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }
                        .padding(28)
                        .frame(width: 360, height: 200, alignment: .bottomLeading)
                        .background(Color.white.opacity(0.08))
                        .clipShape(RoundedRectangle(cornerRadius: 20))
                    }
                    .buttonStyle(.card)
                }
            }
            .padding(60)
        }
        .navigationTitle("Collections")
    }
}

struct AccountScreen: View {
    @ObservedObject var store: PrismTVStore

    var body: some View {
        VStack(spacing: 28) {
            if let user = store.auth?.user {
                Text(user.displayName)
                    .font(.largeTitle.bold())
                Text("@\(user.username) · \(store.serverURLString)")
                    .font(.headline)
                    .foregroundStyle(.secondary)
            }
            HStack(spacing: 24) {
                Button("Refresh Library") {
                    Task { await store.refreshLibrary() }
                }
                Button("Sign Out", role: .destructive) {
                    Task { await store.signOut() }
                }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}
